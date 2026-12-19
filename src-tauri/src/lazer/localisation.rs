//! lazer's UI strings in the user's language, read from the installed
//! `osu.Game.Resources` assembly and its satellite for the culture
//! (lazer 源码: osu.Game/Localisation/ResourceManagerLocalisationStore.cs,
//! osu.Game/Extensions/LanguageExtensions.cs, osu.Game/Localisation/Language.cs,
//! osu.Game/OsuGameBase.cs). The tables are .NET binary `.resources`
//! files; only their format is followed (dotnet/runtime `ResourceReader`).

use std::{collections::HashMap, path::Path, sync::Mutex};

use super::resources::ResourceDll;

/// `Language` members, in declaration order (`debug` is a debug-build-only member).
const LANGUAGES: [&str; 38] = [
    "en", "be", "bg", "ca", "cs", "da", "de", "el", "es", "es_419", "fi", "fil", "fr", "hr_hr", "hu", "id", "it", "ja",
    "ko", "lt", "lv_lv", "ms_my", "nl", "no", "pl", "pt", "pt_br", "ro", "ru", "sk", "sl", "sr", "sv", "th", "tr", "uk",
    "vi", "zh",
];

/// The culture lazer localises with: framework.ini's `Locale` read as a
/// `Language` (`LanguageExtensions.TryParseCultureCode`), then
/// `ToCultureCode`. Anything unparseable is English here (lazer would
/// pick the system UI culture's closest language).
pub fn culture_from_locale(locale: &str) -> String {
    if locale == "zh-tw" || locale == "zh_hant" {
        return "zh-tw".into();
    }
    let name = locale.replace('-', "_");
    match LANGUAGES.iter().find(|l| **l == name) {
        Some(l) => l.replace('_', "-"),
        None => "en".into(),
    }
}

/// framework.ini of lazer's host storage (`%APPDATA%\osu`), where the
/// framework keeps `Locale`.
pub fn user_culture() -> String {
    culture_from_locale(&framework_setting("Locale").unwrap_or_default())
}

/// framework.ini in lazer's host storage.
pub fn framework_ini() -> Option<String> {
    let dir = std::env::var_os("APPDATA")?;
    std::fs::read_to_string(Path::new(&dir).join("osu").join("framework.ini")).ok()
}

/// A value of framework.ini in lazer's host storage.
pub(super) fn framework_setting(name: &str) -> Option<String> {
    let ini = framework_ini()?;
    ini.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == name).then(|| value.trim().to_string())
    })
}

/// `FrameworkSetting.ShowUnicode` (default off): `RomanisableString`
/// shows the original-language text when on.
pub fn show_unicode() -> bool {
    framework_setting("ShowUnicode").is_some_and(|v| v.eq_ignore_ascii_case("true"))
}

/// .NET's satellite fallback for a culture: itself, then its parents.
fn culture_chain(culture: &str) -> Vec<String> {
    let lower = culture.to_ascii_lowercase();
    let mut chain = vec![culture.to_string()];
    match lower.as_str() {
        "zh-tw" | "zh-hk" | "zh-mo" => chain.push("zh-Hant".into()),
        "zh-cn" | "zh-sg" => chain.push("zh-Hans".into()),
        _ => {}
    }
    if let Some((language, _)) = lower.split_once('-') {
        chain.push(language.to_string());
    }
    chain.dedup();
    chain
}

type Table = HashMap<String, String>;

/// `ResourceManagerLocalisationStore` for one culture.
pub struct Localiser {
    culture: String,
    /// The satellite assemblies along the culture's fallback chain, then
    /// the main assembly with the neutral tables.
    assemblies: Vec<ResourceDll>,
    tables: Mutex<HashMap<String, Vec<Option<Table>>>>,
}

impl Localiser {
    pub fn open(app_dir: &Path, culture: &str) -> Self {
        let mut assemblies: Vec<ResourceDll> = culture_chain(culture)
            .iter()
            .filter_map(|c| ResourceDll::open(&app_dir.join(c).join("osu.Game.Resources.resources.dll")).ok())
            .collect();
        if let Ok(main) = ResourceDll::open(&app_dir.join(super::install::RESOURCES_DLL)) {
            assemblies.push(main);
        }
        Localiser { culture: culture.to_string(), assemblies, tables: Mutex::new(HashMap::new()) }
    }

    pub fn culture(&self) -> &str {
        &self.culture
    }

    /// The translation for `namespace:key`; `None` sends the caller to the
    /// string's English fallback, as lazer does for English and for keys
    /// no table has.
    pub fn get(&self, lookup: &str) -> Option<String> {
        let (namespace, key) = lookup.split_once(':')?;
        if self.culture == "en" {
            return None;
        }
        let mut tables = self.tables.lock().ok()?;
        let tables = tables.entry(namespace.to_string()).or_insert_with(|| {
            self.assemblies.iter().map(|dll| table(dll, namespace)).collect()
        });
        tables.iter().flatten().find_map(|t| t.get(key).cloned())
    }
}

/// The `<namespace>[.<culture>].resources` table of one assembly.
fn table(dll: &ResourceDll, namespace: &str) -> Option<Table> {
    let neutral = format!("{namespace}.resources");
    let name = dll.names().find(|name| {
        **name == neutral
            || name.strip_prefix(namespace).and_then(|rest| rest.strip_prefix('.')).and_then(|rest| rest.strip_suffix(".resources")).is_some_and(|c| !c.contains('.'))
    })?.to_string();
    let bytes = dll.read_manifest(&name).ok()??;
    read_resources(&bytes).ok()
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn i32(&mut self) -> Result<i32, String> {
        let b = self.bytes.get(self.pos..self.pos + 4).ok_or("truncated .resources")?;
        self.pos += 4;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// `BinaryReader.Read7BitEncodedInt`.
    fn varint(&mut self) -> Result<usize, String> {
        let mut value = 0usize;
        for shift in (0..35).step_by(7) {
            let b = *self.bytes.get(self.pos).ok_or("truncated .resources")?;
            self.pos += 1;
            value |= usize::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err("bad 7-bit integer".into())
    }

    fn take(&mut self, len: usize) -> Result<&[u8], String> {
        let b = self.bytes.get(self.pos..self.pos + len).ok_or("truncated .resources")?;
        self.pos += len;
        Ok(b)
    }

    /// `BinaryReader.ReadString`: a 7-bit length, then UTF-8.
    fn string(&mut self) -> Result<String, String> {
        let len = self.varint()?;
        Ok(String::from_utf8_lossy(self.take(len)?).into_owned())
    }
}

/// The string entries of a binary `.resources` file (format version 2).
fn read_resources(bytes: &[u8]) -> Result<Table, String> {
    let mut r = Reader { bytes, pos: 0 };
    if r.i32()? as u32 != 0xBEEF_CACE {
        return Err("not a .resources file".into());
    }
    let _header_version = r.i32()?;
    let skip = usize::try_from(r.i32()?).map_err(|_| "bad header")?;
    r.take(skip)?;
    let version = r.i32()?;
    if version != 2 {
        return Err(format!("unsupported .resources version {version}"));
    }
    let count = usize::try_from(r.i32()?).map_err(|_| "bad count")?;
    let types = usize::try_from(r.i32()?).map_err(|_| "bad type count")?;
    for _ in 0..types {
        r.string()?;
    }
    // Padding ("PAD...") to an 8-byte boundary.
    r.pos = (r.pos + 7) & !7;
    r.take(count * 4)?; // name hashes
    let positions: Vec<usize> = (0..count).map(|_| r.i32().map(|v| v as usize)).collect::<Result<_, _>>()?;
    let data_start = usize::try_from(r.i32()?).map_err(|_| "bad data offset")?;
    let names_start = r.pos;
    let mut table = Table::new();
    for position in positions {
        let mut n = Reader { bytes, pos: names_start + position };
        let len = n.varint()?;
        let utf16: Vec<u16> = n.take(len)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let name = String::from_utf16_lossy(&utf16);
        let offset = usize::try_from(n.i32()?).map_err(|_| "bad value offset")?;
        let mut v = Reader { bytes, pos: data_start + offset };
        // ResourceTypeCode.String.
        if v.varint()? == 1 {
            table.insert(name, v.string()?);
        }
    }
    Ok(table)
}

/// `CultureInfo.DateTimeFormat` pieces for the dates lazer formats
/// (`d MMMM yyyy HH:mm` / `h:mm tt`); cultures without data here use the
/// invariant ones.
fn date_names(culture: &str) -> ([&'static str; 12], [&'static str; 2]) {
    if culture.starts_with("zh") {
        (["一月", "二月", "三月", "四月", "五月", "六月", "七月", "八月", "九月", "十月", "十一月", "十二月"], ["上午", "下午"])
    } else {
        (
            ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"],
            ["AM", "PM"],
        )
    }
}

/// lazer 源码: osu.Game/Screens/Ranking/Expanded/PlayedOnText.cs, the
/// local time as `d MMMM yyyy HH:mm` (or `d MMMM yyyy h:mm tt`).
pub fn played_on(local: [u32; 5], culture: &str, prefer_24_hour: bool) -> String {
    let [year, month, day, hour, minute] = local;
    let (months, designators) = date_names(culture);
    let month = months[(month.clamp(1, 12) - 1) as usize];
    if prefer_24_hour {
        format!("{day} {month} {year:04} {hour:02}:{minute:02}")
    } else {
        let h12 = if hour % 12 == 0 { 12 } else { hour % 12 };
        format!("{day} {month} {year:04} {h12}:{minute:02} {}", designators[usize::from(hour >= 12)])
    }
}

/// A replay timestamp (.NET ticks, UTC) in the user's local time:
/// year, month, day, hour, minute.
#[cfg(windows)]
pub fn local_time(ticks: i64) -> Option<[u32; 5]> {
    use std::ptr::null;
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTimeEx},
    };
    // .NET ticks count from 0001-01-01, FILETIME from 1601-01-01.
    const FILETIME_EPOCH_TICKS: i64 = 504_911_232_000_000_000;
    let ticks = u64::try_from(ticks.checked_sub(FILETIME_EPOCH_TICKS)?).ok()?;
    let file_time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // Both outputs are initialised buffers; a null zone is the user's.
    unsafe {
        if FileTimeToSystemTime(&file_time, &mut utc) == 0 || SystemTimeToTzSpecificLocalTimeEx(null(), &utc, &mut local) == 0 {
            return None;
        }
    }
    Some([local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute].map(u32::from))
}

#[cfg(not(windows))]
pub fn local_time(ticks: i64) -> Option<[u32; 5]> {
    // UTC without a local zone database.
    let secs = (ticks - 621_355_968_000_000_000).div_euclid(10_000_000);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    Some([year as u32, month as u32, day as u32, (sod / 3600) as u32, ((sod % 3600) / 60) as u32])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locales_map_to_lazer_culture_codes() {
        assert_eq!(culture_from_locale("zh"), "zh");
        assert_eq!(culture_from_locale("zh-tw"), "zh-tw");
        assert_eq!(culture_from_locale("pt-br"), "pt-br");
        assert_eq!(culture_from_locale(""), "en");
        assert_eq!(culture_chain("zh-tw"), ["zh-tw", "zh-Hant", "zh"]);
    }

    #[test]
    fn dates_follow_the_played_on_pattern() {
        assert_eq!(played_on([2026, 11, 6, 9, 5], "zh", true), "6 十一月 2026 09:05");
        assert_eq!(played_on([2026, 1, 26, 0, 30], "en", false), "26 January 2026 12:30 AM");
    }

    #[test]
    fn reads_string_entries_of_a_resources_file() {
        // magic, header v1 with an empty skip block, set v2, one entry.
        let mut b = Vec::new();
        b.extend(0xBEEF_CACEu32.to_le_bytes());
        b.extend(1i32.to_le_bytes());
        b.extend(0i32.to_le_bytes());
        b.extend(2i32.to_le_bytes());
        b.extend(1i32.to_le_bytes());
        b.extend(0i32.to_le_bytes());
        while b.len() % 8 != 0 {
            b.push(b'P');
        }
        b.extend(0i32.to_le_bytes()); // hash
        b.extend(0i32.to_le_bytes()); // name position
        let name: Vec<u8> = "k".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let data_start = b.len() + 4 + 1 + name.len() + 4;
        b.extend((data_start as i32).to_le_bytes());
        b.push(name.len() as u8);
        b.extend(&name);
        b.extend(0i32.to_le_bytes());
        b.push(1);
        let value = "当前进度".as_bytes();
        b.push(value.len() as u8);
        b.extend(value);
        assert_eq!(read_resources(&b).unwrap().get("k").map(String::as_str), Some("当前进度"));
    }
}
