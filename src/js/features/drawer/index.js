// Settings panel (docs/dev/frontend.md §7): slides in from the
// left with an icon rail of four sections — 谱面 (object counts + local
// offset) / 播放 (the set-once playback settings) / 皮肤 (the skin stack and
// list, owned by features/skins) / 高级 (debug stats + general settings) —
// and a search box that filters setting rows across all sections.
//
// ⚙ in the dock and Ctrl+O (core/keys) toggle it; clicking outside or Esc
// closes it. Open state lives in the store (drawerOpen); features/chrome
// slides it and keeps the dock up while it is open. The tweak-while-watching
// controls (Auto, score mode, score meter, background dim) live in the
// replay panel but are still wired here by id.
//
// There is no rate control (docs/dev/frontend.md §1): a replay
// plays at the rate its mods imply, an Auto session at 1.0x or at the rate of
// the replay it was switched from.
//
// Closing the panel (any path) commits the skins page's pending draft
// (`ctx.skins.applyDraft()`); `ctx.drawer.openTab(name)` opens it on a tab.

import { $ } from '../../core/dom.js';
import { errorMessage, saveConfig } from '../../core/ipc.js';
import { applyBgBrightness, applyProgressBar, applyScoreboard, applyScoreMeter, applySkip, applyStageLayout, STAGE_PAN_LIMIT } from '../../core/loop.js';
import { effectiveBgBrightness, normalizeBgBrightness } from '../../core/store.js';
import { perfLines } from '../../core/preview-perf.js';
import { play as playSound } from '../../core/sfx.js';

let ctx = null;
let drawer = null;
let toggleBtn = null;
let tabs = null;
let panels = null;
let currentTab = null;
let body = null;
let searchInput = null;

// 播放页
let autoSwitch = null;
let scoreboardSwitch;

// 播放页 · 轨道位置
let stageFollowSwitch = null;
let stagePanBlock = null;
let stagePanSlider = null;
let stagePanValue = null;
let scoreModeGroup;
let scoreMeter;
let scoreMeterSize;
let progressBar;
let scoreMeterSizeValue;
let lastLazerHud;
let lastMeterMode;
let lastMeterSize;
let lastProgressBar;
let lastScoreMode = null;
// 前奏跳过控件（播放页）。
let skipMode;
let skipAt;
let skipAtValue;
let skipHint;
let lastSkipKey = null;
let stageSaveTimer = null;

let bgDimSlider = null;
let bgDimValue = null;
let bgDimReset;
let bgDimTimer = null;
let lastBgBrightness = null;

// 谱面页
let objectsNode = null;
let objectsSeen = null;

// 高级页
let debugStats = null;
let lastDebugText = null;

function applyOpen(next) {
  if (store_open() === next) return;
  ctx.store.set({ drawerOpen: next });
}

function store_open() {
  return !!ctx.store.get().drawerOpen;
}

function toggle() {
  applyOpen(!store_open());
}

// Keys.js Esc chain + outside-click land here. Returns whether it was open.
function close() {
  const was = store_open();
  if (was) ctx.store.set({ drawerOpen: false });
  return was;
}

function switchTab(name) {
  if (searchInput.value) clearSearch();
  currentTab = name;
  for (const tab of tabs.children) {
    const active = tab.dataset.tab === name;
    tab.classList.toggle('is-current', active);
    tab.setAttribute('aria-selected', String(active));
  }
  for (const panel of panels) {
    panel.hidden = panel.dataset.panel !== name;
  }
  renderDebug();
}

// --- 搜索 -----------------------------------------------------------------------

// Rows = the direct children of each section after its heading, grouped by
// the .lz-subtitle above them. A row matches on its visible text (labels,
// values, option names). A matching section heading shows the whole
// section, a matching subtitle its whole group; a subtitle stays while any
// row of its group matches. Sections with no match hide. Filtering uses a
// class, never [hidden], which rows such as #stage-pan-block already use for
// their own logic. A hit on such a [hidden] row shows the row above it
// instead — the control that unhides it (#stage-follow-switch).
function applySearch() {
  const q = searchInput.value.trim().toLowerCase();
  if (!q) {
    clearSearch();
    switchTab(currentTab);
    return;
  }
  body.classList.add('is-searching');
  const matches = (node) => node.textContent.toLowerCase().includes(q);
  for (const panel of panels) {
    const rows = Array.from(panel.children).filter((n) => !n.classList.contains('lz-section-title'));
    const heading = panel.querySelector(':scope > .lz-section-title');
    const whole = !!heading && matches(heading);
    let any = whole;
    let group = { title: null, rows: [] };
    const groups = [group];
    for (const row of rows) {
      if (row.classList.contains('lz-subtitle')) groups.push(group = { title: row, rows: [] });
      else group.rows.push(row);
    }
    for (const { title, rows: members } of groups) {
      const all = whole || (!!title && matches(title));
      // The skin apply bar is never filtered out: it may unhide after the
      // search ran (a skin picked from the results) and must stay usable.
      const isApplyBar = (row) => row.id === 'skin-apply-bar';
      const hit = members.map((row) => all || isApplyBar(row) || matches(row));
      members.forEach((row, i) => {
        if (hit[i] && row.hidden && i > 0 && !isApplyBar(row)) hit[i - 1] = true;
      });
      let hits = 0;
      members.forEach((row, i) => {
        const shown = hit[i] && !row.hidden;
        row.classList.toggle('is-filtered-out', !hit[i]);
        if (shown) hits += 1;
      });
      if (title) title.classList.toggle('is-filtered-out', !all && hits === 0);
      any ||= hits > 0 || all;
    }
    panel.hidden = !any;
  }
}

function clearSearch() {
  searchInput.value = '';
  body.classList.remove('is-searching');
  for (const row of drawer.querySelectorAll('.is-filtered-out')) row.classList.remove('is-filtered-out');
}

// --- 谱面页 -------------------------------------------------------------------

function renderInfoCard(s) {
  const objects = s.taps != null
    ? `${window.I18N.t('info.note')} × ${s.taps} · ${window.I18N.t('info.ln')} × ${s.holds ?? 0}`
    : '—';
  if (objects === objectsSeen) return;
  objectsSeen = objects;
  objectsNode.textContent = objects;
}

// --- 高级页 --------------------------------------------------------------------

// Same data as the on-canvas perf HUD (core/loop perfSample), pulled at 2 Hz
// while the drawer sits on the 高级 tab.
function renderDebug() {
  if (!store_open() || currentTab !== 'advanced') return;
  const s = ctx.store.get();
  const p = ctx.perf.stats();
  const t = (key) => window.I18N.t(key);
  const lines = [
    ...perfLines(s, p),
    `${t('debug.servo')} ${(p.latencyMs ?? 0).toFixed(0)}ms · ${t('debug.audio')} ${p.audioReady ? t('debug.audio.ready') : t('debug.audio.none')}`,
    s.build ? `${t('debug.build')} ${s.build}` : null,
    s.sessionKind ? `${t('debug.session')} ${s.sessionKind}` : null,
  ].filter(Boolean);
  const text = lines.join('\n');
  if (text !== lastDebugText) {
    lastDebugText = text;
    debugStats.textContent = text;
  }
}

// --- Auto 开关 -----------------------------------------------------------------

function onAutoChange() {
  const s = ctx.store.get();
  if (autoSwitch.checked && s.sessionKind === 'replay' && s.replayChartPath) {
    // Enter Auto at the replay's own rate.
    void ctx.sessions.openAutoSession(s.replayChartPath, false, s.rate || 1.0, true);
  } else if (!autoSwitch.checked && s.sessionKind === 'auto' && s.osrPath) {
    // Back to the replay the Auto session came from.
    void ctx.sessions.openReplay(s.osrPath, true);
  }
  autoSwitch.blur();
}

// --- 轨道位置 --------------------------------------------------------

function fmtPan(v) {
  return v > 0 ? `+${v}` : String(v);
}

// config.json 落盘（沿用 I18N.set/saveLastSkin 的 read-modify-write）：
// 开关切换立即；滑块拖动防抖 300ms（键盘步进会连发 input，拖动的每一
// 格都落盘是纯浪费）。load 失败不落盘——非致命：本会话设置仍生效。
function scheduleStageSave(delay) {
  clearTimeout(stageSaveTimer);
  stageSaveTimer = setTimeout(() => {
    const s = ctx.store.get();
    void (async () => {
      try {
        await saveConfig({
          stage_follow_skin: s.stageFollowSkin,
          stage_pan_x: s.stagePanX,
        });
      } catch (e) {
        ctx.store.setStatus(errorMessage(e));
      }
    })();
  }, delay);
}

function onStageFollowChange() {
  ctx.store.set({ stageFollowSkin: stageFollowSwitch.checked });
  applyStageLayout();
  scheduleStageSave(0);
  stageFollowSwitch.blur(); // keep Space = play/pause (docs/dev/frontend.md §14)
}

// 计分模式：'v1' | 'v2' | 'lazer'——wasm 侧重建判定层 + hub
// （换规则重判），画面全链跟随；只管当前回放，不落盘（打开回放时跟随
// 回放本身的模式）。
function onScoreModeChange(mode) {
  if (!ctx.sessions || typeof ctx.sessions.setScoreMode !== 'function') return;
  if (ctx.store.get().scoreMode === mode) return; // 同值 no-op（不重跑重建）
  ctx.sessions.setScoreMode(mode);
}

function onStagePanInput() {
  const v = Number(stagePanSlider.value);
  stagePanValue.textContent = fmtPan(v);
  ctx.store.set({ stagePanX: v });
  applyStageLayout();
  scheduleStageSave(300);
}

function onStagePanPointerUp() {
  stagePanSlider.blur(); // keep Space = play/pause (docs/dev/frontend.md §14)
  scheduleStageSave(0); // 松手立即落盘（取消在途的拖动静默定时器）
}

function renderBgDimValue() {
  const value = `${bgDimSlider.value}%`;
  bgDimValue.textContent = value;
  bgDimSlider.setAttribute('aria-valuetext', value);
}

function applyBgDim(brightness = normalizeBgBrightness(1 - Number(bgDimSlider.value) / 100)) {
  clearTimeout(bgDimTimer);
  bgDimTimer = null;
  const key = ctx.store.get().renderMode === 'lazer' ? 'lazerBgBrightness' : 'bgBrightness';
  if (ctx.store.get()[key] !== brightness) {
    ctx.store.set({ [key]: brightness });
    applyBgBrightness();
  }
}

function onBgDimInput() {
  if (ctx.store.get().renderMode === 'lazer') {
    applyBgDim();
    return;
  }
  renderBgDimValue();
  // Static-stage rebuilds and GPU uploads are costlier than updating the label.
  if (bgDimTimer === null) bgDimTimer = setTimeout(applyBgDim, 100);
}

function onBgDimChange() {
  applyBgDim();
  saveBgDim();
}

function saveBgDim() {
  const s = ctx.store.get();
  const patch = s.renderMode === 'lazer' ? { lazer_bg_brightness: s.lazerBgBrightness } : { bg_brightness: s.bgBrightness };
  void saveConfig(patch).catch((error) => {
    ctx.store.setStatus(errorMessage(error));
  });
}

let lastLocale = null;
let wasOpen = false;

function refreshTooltips() {
  const t = window.I18N.t;
  const label = t('settings.title');
  toggleBtn.title = label;
  toggleBtn.setAttribute('aria-label', label);
  for (const tab of tabs.children) {
    const name = t(`drawer.tab.${tab.dataset.tab}`);
    tab.title = name;
    tab.setAttribute('aria-label', name);
  }
  searchInput.placeholder = t('settings.search');
  searchInput.setAttribute('aria-label', t('settings.search'));
  // title 挂 label：.switch-input 是视觉隐藏元素（opacity 0 / 1px），
  // 悬停提示必须落在可见的整行 label 上。
  stageFollowSwitch.closest('.auto-switch-row').title = window.I18N.t('stage.follow');
  stagePanSlider.title = window.I18N.t('stage.pan');
}

// 前奏跳过控件：不可跳的谱面整组禁用；滑条上限 = 游玩开始到跳过目标的成片秒数。
function renderSkip(s) {
  const plan = s.skipPlan;
  const key = `${s.locale}|${s.skipMode}|${s.skipAtSec}|${JSON.stringify(plan)}|${s.playStartMs}|${s.rate}`;
  if (key === lastSkipKey) return;
  lastSkipKey = key;
  const t = window.I18N.t;
  skipMode.value = s.skipMode;
  skipMode.disabled = !plan;
  const maxSec = plan ? Math.max(0, (plan.targetMs - s.playStartMs) / s.rate / 1000 - 0.1) : 0;
  skipAt.max = String(Math.floor(maxSec * 10) / 10);
  skipAt.value = String(s.skipAtSec);
  skipAt.disabled = !plan || s.skipMode !== 'at';
  skipAtValue.value = `${s.skipAtSec.toFixed(1)} s`;
  skipHint.textContent = !plan ? t('skip.none')
    : (s.skipMode === 'follow' && plan.clickMs == null ? t('skip.notSkipped') : '');
}

export default {
  id: 'drawer',
  init(ctxRef) {
    ctx = ctxRef;
    drawer = $('drawer');
    toggleBtn = $('drawer-toggle');
    tabs = $('drawer-tabs');
    panels = Array.from(drawer.querySelectorAll('.drawer-panel'));
    body = drawer.querySelector('.drawer-body');
    searchInput = $('settings-search');
    debugStats = $('debug-stats');
    switchTab(tabs.querySelector('.drawer-tab.is-current').dataset.tab);
    autoSwitch = $('auto-switch');
    scoreboardSwitch = $('scoreboard-switch');
    stageFollowSwitch = $('stage-follow-switch');
    stagePanBlock = $('stage-pan-block');
    stagePanSlider = $('stage-pan-slider');
    stagePanValue = $('stage-pan-value');
    bgDimSlider = $('bg-dim-slider');
    bgDimValue = $('bg-dim-value');
    bgDimReset = $('bg-dim-reset');
    scoreModeGroup = $('score-mode-group');
    scoreMeter = $('score-meter');
    scoreMeterSize = $('score-meter-size');
    progressBar = $('progress-bar');
    scoreMeterSizeValue = $('score-meter-size-value');
    skipMode = $('skip-mode');
    skipAt = $('skip-at');
    skipAtValue = $('skip-at-value');
    skipHint = $('skip-hint');
    // 平移滑块范围单源（index.html 不写死）：loop 的 STAGE_PAN_LIMIT，
    // 与 Rust render::STAGE_PAN_LIMIT 同步。
    stagePanSlider.min = String(-STAGE_PAN_LIMIT);
    stagePanSlider.max = String(STAGE_PAN_LIMIT);
    objectsNode = $('drawer-info-objects');
    searchInput.addEventListener('input', applySearch);

    ctx.drawer = {
      toggle,
      close,
      openTab: (name) => {
        switchTab(name);
        applyOpen(true);
      },
    };

    toggleBtn.addEventListener('click', () => {
      toggle();
      toggleBtn.blur(); // keep Space = play/pause (docs/dev/frontend.md §14)
    });
    tabs.addEventListener('click', (e) => {
      const tab = e.target.closest('.drawer-tab');
      if (tab) switchTab(tab.dataset.tab);
    });
    // 点空白丝滑收回（docs/dev/frontend.md §7）：panel 与 ⚙ 之外的任何按下。
    document.addEventListener('mousedown', (e) => {
      // The dispatch path, not e.target.contains: a skin row re-renders on
      // its own mousedown, so the target is already detached here.
      // #skin-quick opens the skins tab itself; closing first would apply
      // a pending skin draft and flicker the panel.
      const path = e.composedPath();
      if (store_open() && !path.includes(drawer) && !path.includes(toggleBtn)
        && !path.some((n) => n.id === 'skin-quick')) {
        close();
      }
    });
    // Esc in the 高级 select never reaches keys.js (input focus yields) —
    // close the drawer from here.
    drawer.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        close();
      }
    });

    autoSwitch.addEventListener('change', onAutoChange);
    scoreboardSwitch.addEventListener('change', () => {
      ctx.store.set({ scoreboard: scoreboardSwitch.checked });
      applyScoreboard();
    });
    stageFollowSwitch.addEventListener('change', onStageFollowChange);
    stagePanSlider.addEventListener('input', onStagePanInput);
    stagePanSlider.addEventListener('pointerup', onStagePanPointerUp);
    bgDimSlider.addEventListener('input', onBgDimInput);
    bgDimSlider.addEventListener('change', onBgDimChange);
    bgDimReset.addEventListener('click', () => {
      applyBgDim(null);
      saveBgDim();
      bgDimReset.blur();
    });
    scoreModeGroup.addEventListener('click', (e) => {
      const b = e.target.closest('[data-mode]');
      if (!b) return;
      onScoreModeChange(b.dataset.mode);
      b.blur(); // keep Space = play/pause (docs/dev/frontend.md §14)
    });
    scoreMeter.addEventListener('change', () => {
      ctx.store.set({ scoreMeter: scoreMeter.value });
      applyScoreMeter();
      void saveConfig({ score_meter: scoreMeter.value }).catch((error) => {
        ctx.store.setStatus(errorMessage(error));
      });
    });
    progressBar.addEventListener('change', () => {
      ctx.store.set({ progressBar: progressBar.value });
      applyProgressBar();
      void saveConfig({ progress_bar: progressBar.value }).catch((error) => {
        ctx.store.setStatus(errorMessage(error));
      });
    });
    skipMode.addEventListener('change', () => {
      ctx.store.set({ skipMode: skipMode.value });
      applySkip();
    });
    skipAt.addEventListener('input', () => {
      ctx.store.set({ skipAtSec: Number(skipAt.value) });
      applySkip();
    });
    scoreMeterSize.addEventListener('input', () => {
      ctx.store.set({ scoreMeterSize: Number(scoreMeterSize.value) });
      applyScoreMeter();
    });
    scoreMeterSize.addEventListener('change', () => {
      void saveConfig({ score_meter_size: Number(scoreMeterSize.value) }).catch((error) => {
        ctx.store.setStatus(errorMessage(error));
      });
    });

    // Debug pull at 2 Hz — the store broadcasts every frame while playing,
    // so the HUD text polls instead of riding onState.
    setInterval(renderDebug, 500);
  },
  onState(s) {
    const open = !!s.drawerOpen;
    // Closing the panel is the skins page's "Done": commit its pending draft.
    // Hooked on the store transition so every close path (Esc, outside click,
    // ⚙, close(), export) is covered; runs synchronously so callers that read
    // the applied stack right after close() already see it.
    if (wasOpen && !open) ctx.skins?.applyDraft();
    if (wasOpen !== open) playSound(open ? 'UI/overlay-pop-in' : 'UI/overlay-pop-out');
    if (open && (!wasOpen || s.locale !== lastLocale)) renderDebug();
    wasOpen = open;
    drawer.setAttribute('aria-hidden', String(!open));
    toggleBtn.setAttribute('aria-expanded', String(open));
    toggleBtn.classList.toggle('is-open', open);

    renderInfoCard(s);

    const isAuto = s.sessionKind === 'auto';
    // Auto switch: checked on Auto sessions; two-way only when both sides
    // exist (pure-chart Auto has no replay to return to).
    autoSwitch.checked = isAuto;
    autoSwitch.disabled = !(isAuto ? s.osrPath : s.sessionKind === 'replay' && s.replayChartPath);
    if (scoreboardSwitch.checked !== s.scoreboard) scoreboardSwitch.checked = s.scoreboard;

    // 轨道位置：开关/滑块读数；关闭开关（手动模式）才显示滑块
    // 块。滑块 value 只在读数不一致时写（拖动中 input 已同步 store，
    // 每帧回写会与手指打架）。
    stageFollowSwitch.checked = !!s.stageFollowSkin;
    stagePanBlock.hidden = !!s.stageFollowSkin;
    const pan = Number(s.stagePanX) || 0;
    if (Number(stagePanSlider.value) !== pan) {
      stagePanSlider.value = String(pan);
      stagePanValue.textContent = fmtPan(pan);
    }
    const lazerHud = s.renderMode === 'lazer';
    if (lastLazerHud !== lazerHud) {
      // A pending stable redraw must never read the new mode's slider.
      clearTimeout(bgDimTimer);
      bgDimTimer = null;
      bgDimReset.hidden = !lazerHud;
    }
    const following = s.lazerBgBrightness === null;
    if (bgDimReset.disabled !== following) bgDimReset.disabled = following;
    const brightness = effectiveBgBrightness(s);
    if (lastLazerHud !== lazerHud || brightness !== lastBgBrightness) {
      lastBgBrightness = brightness;
      bgDimSlider.value = String(Math.round((1 - brightness) * 100));
      renderBgDimValue();
    }
    // 计分模式：选中态（值不变不写 DOM——store 每 tick 广播）。
    const mode = s.scoreMode === 'v2' || s.scoreMode === 'lazer' ? s.scoreMode : 'v1';
    if (mode !== lastScoreMode) {
      lastScoreMode = mode;
      for (const b of scoreModeGroup.querySelectorAll('[data-mode]')) {
        b.classList.toggle('is-active', b.dataset.mode === mode);
        b.setAttribute('aria-checked', String(b.dataset.mode === mode));
      }
    }
    renderSkip(s);
    if (lastLazerHud !== lazerHud || lastMeterMode !== s.scoreMeter) {
      scoreMeterSize.disabled = lazerHud || s.scoreMeter === 'off';
    }
    if (lastLazerHud !== lazerHud || s.locale !== lastLocale) {
      // Settings search reads textContent, including hidden descendants.
      $('lazer-meter-size-hint').textContent = lazerHud ? window.I18N.t('meter.lazerSize') : '';
      if (searchInput.value.trim()) applySearch();
    }
    if (lastLazerHud !== lazerHud) {
      lastLazerHud = lazerHud;
      scoreMeter.disabled = lazerHud;
      progressBar.disabled = lazerHud;
      $('lazer-hud-hint').hidden = !lazerHud;
      $('lazer-meter-size-hint').hidden = !lazerHud;
      for (const control of [scoreMeter, progressBar, scoreMeterSize]) {
        if (lazerHud) {
          control.setAttribute('aria-describedby', control === scoreMeterSize ? 'lazer-meter-size-hint' : 'lazer-hud-hint');
        } else {
          control.removeAttribute('aria-describedby');
        }
      }
    }
    if (lastMeterMode !== s.scoreMeter) {
      lastMeterMode = s.scoreMeter;
      scoreMeter.value = s.scoreMeter;
    }
    if (lastProgressBar !== s.progressBar) {
      lastProgressBar = s.progressBar;
      progressBar.value = s.progressBar;
    }
    if (lastMeterSize !== s.scoreMeterSize) {
      lastMeterSize = s.scoreMeterSize;
      scoreMeterSize.value = String(s.scoreMeterSize);
      scoreMeterSizeValue.value = `${s.scoreMeterSize}×`;
    }
    if (s.locale !== lastLocale) {
      lastLocale = s.locale;
      refreshTooltips();
      objectsSeen = null;
      renderInfoCard(s);
    }
  },
};
