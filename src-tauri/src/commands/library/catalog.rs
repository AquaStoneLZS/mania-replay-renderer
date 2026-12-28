//! An immutable catalog of native mania charts. A folder identifies a local
//! pack, never a song title. Shared MD5s join partially overlapping packs.

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use base64::Engine as _;
use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    beatmap_resources::SetFiles,
    recent::{self, BeatmapMeta},
};

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct SongQuery {
    pub(super) osu_path: String,
    pub(super) refresh: bool,
    source: String,
    search: String,
    keys: u32,
    sort: String,
    offset: usize,
    limit: usize,
    focus_md5: Option<String>,
}

pub(super) struct Location {
    pub source: &'static str,
    pub stars: Option<f32>,
    pub path: PathBuf,
    /// Only the background references needed for thumbnails in lazer.
    pub stored: Option<Arc<SetFiles>>,
}

struct Chart {
    md5: String,
    meta: BeatmapMeta,
    search: String,
    locations: Vec<Location>,
}

impl Chart {
    fn matches(&self, query: &SongQuery, terms: &recent::Query) -> bool {
        (query.keys == 0 || query.keys == self.meta.keys)
            && terms.matches_text(&self.search)
            && self.locations.iter().any(|l| query.includes(l) && terms.matches_rating(self.meta.keys, l.stars))
    }

    fn sources(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.locations.iter().map(|l| l.source)
    }
}

impl SongQuery {
    fn includes(&self, location: &Location) -> bool {
        self.source.is_empty() || self.source == "all" || self.source == location.source
    }
}

#[derive(Default)]
pub(super) struct Builder {
    by_md5: HashMap<String, usize>,
    charts: Vec<Chart>,
    folders: HashMap<(&'static str, String), usize>,
    parents: Vec<usize>,
    pub errors: Vec<&'static str>,
}

impl Builder {
    fn root(&mut self, mut i: usize) -> usize {
        while self.parents[i] != i {
            self.parents[i] = self.parents[self.parents[i]];
            i = self.parents[i];
        }
        i
    }

    pub fn add(&mut self, folder: String, md5: &str, meta: BeatmapMeta, location: Location) {
        if md5.len() != 32 || !md5.bytes().all(|b| b.is_ascii_hexdigit()) {
            return;
        }
        let md5 = md5.to_ascii_lowercase();
        let source = location.source;
        let i = *self.by_md5.entry(md5.clone()).or_insert_with(|| {
            let i = self.charts.len();
            self.parents.push(i);
            let search =
                [&meta.title, &meta.artist, &meta.title_unicode, &meta.artist_unicode, &meta.version, &meta.creator]
                    .map(|s| s.as_str())
                    .join("\n")
                    .to_lowercase();
            self.charts.push(Chart { md5, meta, search, locations: Vec::new() });
            i
        });
        let locations = &mut self.charts[i].locations;
        if !locations.iter().any(|l| l.source == source && l.path == location.path) {
            locations.push(location);
        }
        let sibling = *self.folders.entry((source, folder)).or_insert(i);
        let (a, b) = (self.root(i), self.root(sibling));
        self.parents[a.max(b)] = a.min(b);
    }

    pub fn finish(mut self) -> Catalog {
        let mut groups = IndexMap::<usize, Vec<Chart>>::new();
        for (i, chart) in std::mem::take(&mut self.charts).into_iter().enumerate() {
            groups.entry(self.root(i)).or_default().push(chart);
        }
        let mut sets = IndexMap::new();
        for mut charts in groups.into_values() {
            let id = charts[0].md5.clone();
            charts.sort_by(|a, b| a.meta.keys.cmp(&b.meta.keys).then(a.meta.version.cmp(&b.meta.version)));
            sets.insert(id, charts);
        }
        // Keep the default listing and tie-break order stable across pages.
        sets.sort_by_cached_key(|id, set| (set[0].meta.title.to_lowercase(), id.clone()));
        Catalog { sets, errors: self.errors }
    }
}

#[derive(Default)]
pub(super) struct Catalog {
    sets: IndexMap<String, Vec<Chart>>,
    errors: Vec<&'static str>,
}

fn sources(iter: impl Iterator<Item = &'static str>) -> Vec<&'static str> {
    let mut out = Vec::new();
    for source in iter {
        if !out.contains(&source) {
            out.push(source);
        }
    }
    out
}

impl Catalog {
    pub fn page(&self, query: &SongQuery) -> Value {
        let terms = recent::Query::parse(&query.search).unwrap_or_default();
        let mut rows: Vec<_> = self
            .sets
            .iter()
            .filter_map(|(id, set)| {
                let first = set.iter().find(|chart| chart.matches(query, &terms))?;
                Some((id, set, first))
            })
            .collect();
        match query.sort.as_str() {
            "artist" => rows.sort_by_cached_key(|(_, _, chart)| chart.meta.artist.to_lowercase()),
            "creator" => rows.sort_by_cached_key(|(_, _, chart)| chart.meta.creator.to_lowercase()),
            "keys" => rows.sort_by_key(|(_, _, chart)| chart.meta.keys),
            _ => {}
        }
        let limit = if query.limit == 0 { 50 } else { query.limit.min(200) };
        let focus = query.focus_md5.as_ref().and_then(|md5| {
            rows.iter()
                .position(|(_, set, _)| set.iter().any(|c| c.md5.eq_ignore_ascii_case(md5) && c.matches(query, &terms)))
        });
        let last_page = rows.len().saturating_sub(1) / limit * limit;
        let offset = focus.map(|i| i / limit * limit).unwrap_or(query.offset).min(last_page);
        let page: Vec<_> = rows
            .iter()
            .skip(offset)
            .take(limit)
            .map(|(id, set, first)| {
                let visible = set.iter().filter(|c| c.matches(query, &terms));
                let mut keys: Vec<_> = visible.clone().map(|c| c.meta.keys).collect();
                let count = keys.len();
                keys.dedup();
                json!({
                    "folder": id, "md5": first.md5, "title": first.meta.title,
                    "artist": first.meta.artist, "creator": first.meta.creator,
                    "count": count, "keys": keys, "sources": sources(visible.flat_map(Chart::sources)),
                })
            })
            .collect();
        json!({
            "sets": page, "total": rows.len(), "offset": offset,
            "focusFolder": focus.map(|i| rows[i].0), "errors": self.errors,
        })
    }

    pub fn diffs(&self, folder: &str, query: &SongQuery) -> Value {
        let terms = recent::Query::parse(&query.search).unwrap_or_default();
        let diffs: Vec<_> = self
            .sets
            .get(folder)
            .into_iter()
            .flatten()
            .filter(|c| c.matches(query, &terms))
            .filter_map(|c| {
                // Delay the filesystem probes until expansion. A stale database
                // record should not mask another installed copy of the chart.
                let location = c.locations.iter().find(|l| {
                    query.includes(l) && terms.matches_rating(c.meta.keys, l.stars) && l.path.is_file()
                })?;
                Some(json!({
                    "md5": c.md5, "version": c.meta.version, "keys": c.meta.keys,
                    "stars": location.stars,
                    "chart_path": location.path, "sources": sources(c.sources()),
                }))
            })
            .collect();
        json!({ "diffs": diffs })
    }

    pub fn thumbnail(&self, folder: &str) -> Option<String> {
        self.sets.get(folder)?.iter().flat_map(|c| &c.locations).find_map(|location| {
            let local;
            let files = match &location.stored {
                Some(files) => files.as_ref(),
                None => {
                    local = SetFiles::Folder(location.path.parent()?.to_owned());
                    &local
                }
            };
            let jpeg = recent::thumb::render(&location.path, files, 480).ok()??;
            Some(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(b: &mut Builder, source: &'static str, folder: &str, id: usize, title: &str, keys: u32) {
        b.add(
            folder.to_owned(),
            &format!("{id:032X}"),
            BeatmapMeta {
                title: title.into(),
                artist: "Music".into(),
                creator: "Mapper".into(),
                version: format!("Difficulty {id}"),
                keys,
                stars: None,
                title_unicode: "原曲".into(),
                artist_unicode: String::new(),
            },
            Location {
                source,
                stars: match source {
                    "stable" => Some(5.513),
                    "lazer" => Some(6.01),
                    _ => None,
                },
                path: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(if source == "stable" {
                    "Cargo.toml"
                } else {
                    "Cargo.lock"
                }),
                stored: None,
            },
        );
    }

    #[test]
    fn rating_and_text_must_match_the_same_difficulty_and_source() {
        let mut b = Builder::default();
        add(&mut b, "stable", "first", 10, "Title", 4);
        add(&mut b, "stable", "first", 11, "Title", 7);
        add(&mut b, "lazer", "other", 10, "Title", 4);
        add(&mut b, "imported", "copy", 10, "Title", 4);
        let catalog = b.finish();
        let mut query = SongQuery { search: "music 4K stars>6".into(), ..Default::default() };
        let page = catalog.page(&query);
        assert_eq!(page["sets"][0]["count"], 1);
        let id = page["sets"][0]["folder"].as_str().unwrap();
        let diffs = catalog.diffs(id, &query);
        assert_eq!(diffs["diffs"].as_array().unwrap().len(), 1);
        assert_eq!(diffs["diffs"][0]["stars"].as_f64().unwrap().round(), 6.0);
        query.source = "stable".into();
        assert_eq!(catalog.page(&query)["total"], 0);
        query.search = "11 4k sr=5.51".into();
        assert_eq!(catalog.page(&query)["total"], 0);
        query.search = "10 keys=4 sr=5.51".into();
        assert_eq!(catalog.page(&query)["total"], 1);
        query.source = "imported".into();
        assert_eq!(catalog.page(&query)["total"], 0);
        query.search.push_str(" stars=?");
        assert_eq!(catalog.page(&query)["total"], 1);
    }

    #[test]
    fn shared_difficulties_join_packs_without_collapsing_same_title_maps() {
        let mut b = Builder::default();
        add(&mut b, "stable", "first", 10, "Title", 4);
        add(&mut b, "stable", "second", 11, "Title", 7);
        add(&mut b, "stable", "third", 12, "Title", 4);
        add(&mut b, "lazer", "other", 10, "Title", 4);
        add(&mut b, "imported", "pack", 13, "Title", 8);
        add(&mut b, "imported", "pack", 10, "Title", 4);
        add(&mut b, "imported", "pack", 11, "Title", 7);
        add(&mut b, "external", "wip", 10, "Title", 4);
        let catalog = b.finish();
        let page = catalog.page(&SongQuery::default());
        assert_eq!(page["total"], 2);
        assert_eq!(page["sets"][0]["count"], 3);
        assert_eq!(page["sets"][0]["keys"], json!([4, 7, 8]));
        let id = page["sets"][0]["folder"].as_str().unwrap();
        let mut query = SongQuery { source: "imported".into(), keys: 4, ..Default::default() };
        let diffs = catalog.diffs(id, &query);
        let rows = diffs["diffs"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["sources"], json!(["stable", "lazer", "imported", "external"]));
        assert!(rows[0]["chart_path"].as_str().unwrap().ends_with("Cargo.lock"));
        query.search = "MUSIC 原曲 mapper difficulty 10".into();
        assert_eq!(catalog.page(&query)["total"], 1);
        query.keys = 7;
        assert_eq!(catalog.page(&query)["total"], 0, "terms and keys must match one difficulty");
    }

    #[test]
    fn page_and_import_focus_only_serialize_the_requested_slice() {
        let mut b = Builder::default();
        let start = std::time::Instant::now();
        for i in (0..10_017).rev() {
            add(&mut b, "imported", &i.to_string(), i, &format!("Song-{i:05}"), if i % 2 == 0 { 7 } else { 4 });
        }
        let catalog = b.finish();
        let indexed = start.elapsed();
        let mut query: SongQuery = serde_json::from_value(json!({
            "limit": 50, "focusMd5": format!("{:032X}", 10_011), "source": "imported",
        }))
        .unwrap();
        let page = catalog.page(&query);
        assert_eq!(page["total"], 10_017);
        assert_eq!(page["offset"], 10_000);
        assert_eq!(page["sets"].as_array().unwrap().len(), 17);
        assert_eq!(page["focusFolder"], page["sets"][11]["folder"]);
        query.focus_md5 = None;
        query.offset = 10_050;
        assert_eq!(catalog.page(&query)["offset"], 10_000);
        query.offset = 50;
        let page = catalog.page(&query);
        assert_eq!(page["sets"][0]["title"], "Song-00050");
        query.sort = "keys".into();
        query.search = "song-000".into();
        let page = catalog.page(&query);
        assert_eq!(page["total"], 100);
        assert_eq!(page["sets"][0]["title"], "Song-00000");
        eprintln!("10017 metadata rows: index {indexed:?}, focus + page + search {:?}", start.elapsed() - indexed);
    }
}
