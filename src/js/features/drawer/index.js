// A single settings scroller with anchored navigation (docs/dev/frontend.md §7).
// The replay panel shares these bindings. Closing the drawer commits skin drafts.
import { frameWidth, PREVIEW_HEIGHTS, requestedTextureMode } from '../../core/aspect.js';
import { $ } from '../../core/dom.js';
import { errorMessage, saveConfig } from '../../core/ipc.js';
import { applyProgressBar, applyScoreboard, applyScoreMeter, applySkip, applyStageLayout, STAGE_PAN_LIMIT } from '../../core/loop.js';
import background from '../settings/background.js';
import { perfLines, resourceLines } from '../../core/preview-perf.js';
import { play as playSound } from '../../core/sfx.js';

let ctx = null;
let drawer = null;
let toggleBtn = null;
let tabs = null;
let panels = null;
let currentTab = null;
let bottomTarget = null;
let beforeSearch = null;
let performanceDetails;
let resourceDetails;
let body = null;
let searchInput = null;

// Playback
let autoButton, replayButton;
let lastSource;
let scoreboardSwitch;
let aspectSelect;
let lastAspectChoice;
let lastDetectedAspect;
let previewHeightSelect, textureSelect, stableSkinSourceSelect;
let lastCanvasAspect, lastTextureMode, lastTextureChoice;

// Lane position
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
// Intro skip.
let skipMode;
let skipAt;
let skipAtValue;
let skipHint;
let lastSkipKey = null;
let stageSaveTimer = null;

// Diagnostics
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
  if (store_open()) searchInput.focus({ preventScroll: true });
}

// Keys.js Esc chain + outside-click land here. Returns whether it was open.
function close() {
  const was = store_open();
  if (was) ctx.store.set({ drawerOpen: false });
  return was;
}

function setCurrent(name) {
  if (currentTab === name) return;
  currentTab = name;
  for (const tab of tabs.children) {
    const active = tab.dataset.tab === name;
    tab.classList.toggle('is-current', active);
    if (active) tab.setAttribute('aria-current', 'location');
    else tab.removeAttribute('aria-current');
  }
}

// Several short sections can share the last possible scroll position.
// Honour the chosen shortcut there, and highlight About on a manual scroll.
function syncLocation() {
  if (!store_open()) return;
  const visible = panels.filter(p => !p.hidden);
  const bottom = body.scrollHeight - body.clientHeight;
  const atEnd = bottom > 1 && body.scrollTop >= bottom - 1;
  const top = body.scrollTop + 24;
  const section = atEnd ? visible.at(-1) : visible.reverse().find(p => p.offsetTop <= top);
  setCurrent((atEnd && bottomTarget) || section?.dataset.panel || null);
}

function jumpTo(name, smooth = false) {
  if (searchInput.value) clearSearch();
  const panel = panels.find(p => p.dataset.panel === name);
  if (!panel) return;
  const y = panel.offsetTop;
  bottomTarget = y >= body.scrollHeight - body.clientHeight - 1 ? name : null;
  const animate = smooth && !window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  body.scrollTo({ top: y, behavior: animate ? 'smooth' : 'auto' });
  if (animate) {
    panel.animate([{ opacity: 0.6, translate: '8px 0' }, { opacity: 1, translate: '0 0' }],
      { duration: 320, easing: getComputedStyle(drawer).getPropertyValue('--ease-out') });
  }
  setCurrent(name);
}

// A section or subtitle match includes its whole group. A hidden
// slider can point to the switch that reveals it.
function applySearch() {
  const q = searchInput.value.trim().toLowerCase();
  $('settings-clear').hidden = !searchInput.value;
  $('settings-close').textContent = window.I18N.t(searchInput.value ? 'settings.escClear' : 'settings.escHint');
  if (!q) {
    if (beforeSearch !== null) {
      $('quick-results').hidden = true;
      for (const panel of panels) panel.hidden = false;
      for (const row of drawer.querySelectorAll('.is-filtered-out')) row.classList.remove('is-filtered-out');
      $('settings-empty').hidden = true;
      body.scrollTop = beforeSearch;
      beforeSearch = null;
      syncLocation();
    }
    return;
  }
  if (beforeSearch === null) beforeSearch = body.scrollTop;
  bottomTarget = null;
  const matches = (node) => node.textContent.toLowerCase().includes(q);
  for (const panel of panels) {
    const [heading, ...rows] = panel.children;
    const whole = matches(heading);
    let subtitle = null;
    let any = false;
    for (const row of rows) {
      if (row.classList.contains('lz-subtitle')) {
        subtitle = row;
        row.classList.add('is-filtered-out');
        continue;
      }
      const hit = whole || (subtitle && matches(subtitle)) || matches(row);
      row.classList.toggle('is-filtered-out', !hit);
      if (!hit) continue;
      if (row.hidden && !row.dataset.reveal) continue;
      if (row.dataset.reveal) $(row.dataset.reveal).classList.remove('is-filtered-out');
      subtitle?.classList.remove('is-filtered-out');
      any = true;
    }
    panel.hidden = !any;
  }
  const allQuick = window.I18N.t('panel.title').toLowerCase().includes(q);
  let quickHit = false;
  for (const link of $('quick-links').children) {
    const target = $(link.dataset.target);
    // Do not include the skin catalogue in settings search.
    const match = matches(link) || matches(target.id === 'skin-picker' ? $('skin-quick-label') : target);
    link.hidden = target.hidden || !(allQuick || match);
    if (!link.hidden) quickHit = true;
  }
  $('quick-results').hidden = !quickHit;
  $('settings-empty').hidden = quickHit || panels.some(p => !p.hidden);
  body.scrollTop = 0;
  syncLocation();
}

function clearSearch() {
  searchInput.value = '';
  applySearch();
}

function escape() {
  if (!searchInput.value) return close();
  clearSearch();
  searchInput.focus({ preventScroll: true });
}

// --- Diagnostics --------------------------------------------------------------------

// Do not sample or sort timing data for a collapsed or off-screen disclosure.
function visibleDetails(details) {
  if (!details.open || details.classList.contains('is-filtered-out')) return false;
  const box = details.getBoundingClientRect();
  const viewport = body.getBoundingClientRect();
  return box.bottom > viewport.top && box.top < viewport.bottom;
}

function renderDebug() {
  if (!store_open()) return;
  const s = ctx.store.get();
  if (visibleDetails(resourceDetails)) {
    const node = $('resource-stats');
    const text = resourceLines(s, ctx.perf.resources()).join('\n');
    if (text !== node.textContent) node.textContent = text;
  }
  if (!visibleDetails(performanceDetails)) return;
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

function renderSource(s) {
  const isAuto = s.sessionKind === 'auto';
  const hasReplay = !!s.osrPath;
  const key = `${s.sessionKind}|${hasReplay}|${!!s.replayChartPath}`;
  if (key === lastSource) return;
  lastSource = key;
  $('play-source').hidden = !s.sessionKind;
  replayButton.hidden = isAuto && !hasReplay;
  replayButton.disabled = !hasReplay;
  autoButton.disabled = !isAuto && !s.replayChartPath;
  for (const [button, active] of [[autoButton, isAuto], [replayButton, !isAuto]]) {
    button.classList.toggle('is-active', active);
    button.setAttribute('aria-pressed', String(active));
  }
  $('quick-more').hidden = !s.sessionKind;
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
  $('settings-clear').setAttribute('aria-label', t('settings.clear'));
  searchInput.placeholder = t('settings.search');
  searchInput.setAttribute('aria-label', t('settings.search'));
  // title 挂 label：.switch-input 是视觉隐藏元素（opacity 0 / 1px），
  // 悬停提示必须落在可见的整行 label 上。
  stageFollowSwitch.closest('.auto-switch-row').title = window.I18N.t('stage.follow');
  stagePanSlider.title = window.I18N.t('stage.pan');
}

// Hide unavailable skips. The slider uses elapsed video seconds, accounting for rate.
function renderSkip(s) {
  const plan = s.skipPlan;
  const key = `${s.locale}|${s.skipMode}|${s.skipAtSec}|${JSON.stringify(plan)}|${s.playStartMs}|${s.rate}`;
  if (key === lastSkipKey) return;
  lastSkipKey = key;
  const t = window.I18N.t;
  skipMode.value = s.skipMode;
  $('quick-skip').hidden = !plan;
  skipMode.disabled = !plan;
  const maxSec = plan ? Math.max(0, (plan.targetMs - s.playStartMs) / s.rate / 1000 - 0.1) : 0;
  skipAt.max = String(Math.floor(maxSec * 10) / 10);
  skipAt.value = String(s.skipAtSec);
  skipAt.disabled = !plan || s.skipMode !== 'at';
  $('skip-time').hidden = skipAt.disabled;
  skipAtValue.value = `${Number(skipAt.value).toFixed(1)} s`;
  skipHint.textContent = plan && s.skipMode === 'follow' && plan.clickMs == null ? t('skip.notSkipped') : '';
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
    performanceDetails = $('performance');
    performanceDetails.addEventListener('toggle', renderDebug);
    resourceDetails = $('resources');
    resourceDetails.addEventListener('toggle', renderDebug);
    body.addEventListener('scroll', syncLocation, { passive: true });
    for (const name of ['wheel', 'touchstart', 'pointerdown']) {
      body.addEventListener(name, () => { bottomTarget = null; }, { passive: true });
    }
    const layout = new ResizeObserver(syncLocation);
    layout.observe(body);
    for (const panel of panels) layout.observe(panel);
    autoButton = $('source-auto');
    replayButton = $('source-replay');
    lastSource = null;
    lastSkipKey = null;
    lastScoreMode = null;
    scoreboardSwitch = $('scoreboard-switch');
    aspectSelect = $('aspect-ratio');
    aspectSelect.addEventListener('change', () => {
      const aspectChoice = aspectSelect.value;
      ctx.store.set({ aspectChoice });
      void saveConfig({ aspect_ratio: aspectChoice }).catch(e => ctx.store.setStatus(errorMessage(e)));
      aspectSelect.blur();
    });
    previewHeightSelect = $('preview-height');
    previewHeightSelect.addEventListener('change', () => {
      const previewHeight = Number(previewHeightSelect.value);
      ctx.store.set({ previewHeight });
      ctx.skins.refreshPreferences();
      void saveConfig({ preview_height: previewHeight }).catch(e => ctx.store.setStatus(errorMessage(e)));
      previewHeightSelect.blur();
    });
    textureSelect = $('texture-mode');
    textureSelect.addEventListener('change', () => {
      const textureChoice = textureSelect.value;
      ctx.store.set({ textureChoice });
      void saveConfig({ texture_mode: textureChoice }).catch(e => ctx.store.setStatus(errorMessage(e)));
      textureSelect.blur();
    });
    stableSkinSourceSelect = $('stable-skin-source');
    stableSkinSourceSelect.addEventListener('change', () => {
      const stableSkinSource = stableSkinSourceSelect.value;
      ctx.store.set({ stableSkinSource });
      ctx.skins.refreshPreferences();
      void saveConfig({ stable_skin_source: stableSkinSource }).catch(e => ctx.store.setStatus(errorMessage(e)));
      stableSkinSourceSelect.blur();
    });
    stageFollowSwitch = $('stage-follow-switch');
    stagePanBlock = $('stage-pan-block');
    stagePanSlider = $('stage-pan-slider');
    stagePanValue = $('stage-pan-value');
    background.init(ctx);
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
    $('quick-settings').addEventListener('click', () => {
      applyOpen(true);
      searchInput.focus({ preventScroll: true });
    });
    $('quick-links').addEventListener('click', (e) => {
      const id = e.target.dataset.target;
      if (!id) return;
      const row = $(id);
      close();
      ctx.chrome.revealPanel();
      if (id === 'quick-more') row.open = true;
      row.scrollIntoView({ block: 'center' });
      row.querySelector('button:not([hidden], :disabled, .compact-reset), input:not(:disabled), select, summary')?.focus({ preventScroll: true });
      row.classList.add('is-located');
      setTimeout(() => row.classList.remove('is-located'), 2200);
    });
    searchInput.addEventListener('input', applySearch);

    $('settings-close').addEventListener('click', escape);
    $('settings-clear').addEventListener('click', () => {
      clearSearch();
      searchInput.focus({ preventScroll: true });
    });

    ctx.drawer = {
      toggle, close, escape,
      openTab(name) {
        applyOpen(true);
        jumpTo(name);
      },
    };

    toggleBtn.addEventListener('click', () => {
      toggle();
      toggleBtn.blur(); // keep Space = play/pause (docs/dev/frontend.md §14)
    });
    tabs.addEventListener('click', (e) => {
      const tab = e.target.closest('.drawer-tab');
      if (tab) jumpTo(tab.dataset.tab, true);
    });
    // 点空白丝滑收回（docs/dev/frontend.md §7）：panel 与 ⚙ 之外的任何按下。
    document.addEventListener('mousedown', (e) => {
      // The dispatch path, not e.target.contains: a skin row re-renders on
      // its own mousedown, so the target is already detached here.
      const path = e.composedPath();
      if (path.includes($('library-dialog')) || path.includes($('skin-destination'))) return;
      if (store_open() && !path.includes(drawer) && !path.includes(toggleBtn) && !path.includes($('quick-settings'))) {
        close();
      }
    });
    // Keep editing and native keyboard activation local to the drawer.
    drawer.addEventListener('keydown', (e) => {
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        if (!e.repeat) escape();
      } else if (e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey && e.key.toLowerCase() === 'o') {
        e.preventDefault();
        e.stopPropagation();
        if (!e.repeat) toggle();
      } else if (e.target.matches('input, select, button, summary, a')) {
        e.stopPropagation();
      }
    });

    autoButton.addEventListener('click', () => {
      const s = ctx.store.get();
      if (s.sessionKind === 'replay' && s.replayChartPath) {
        void ctx.sessions.openAutoSession(s.replayChartPath, false, s.rate || 1, true);
      }
      autoButton.blur();
    });
    replayButton.addEventListener('click', () => {
      const s = ctx.store.get();
      if (s.sessionKind === 'auto' && s.osrPath) void ctx.sessions.openReplay(s.osrPath, true);
      replayButton.blur();
    });
    $('score-mode-reset').addEventListener('click', () => {
      onScoreModeChange(ctx.store.get().originalScoreMode);
      $('score-mode-reset').blur();
    });
    $('quick-more').querySelector('summary').addEventListener('keydown', e => {
      if (e.key === ' ' || e.key === 'Enter') e.stopPropagation();
    });
    scoreboardSwitch.addEventListener('change', () => {
      ctx.store.set({ scoreboard: scoreboardSwitch.checked });
      applyScoreboard();
    });
    stageFollowSwitch.addEventListener('change', onStageFollowChange);
    stagePanSlider.addEventListener('input', onStagePanInput);
    stagePanSlider.addEventListener('pointerup', onStagePanPointerUp);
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
    if (wasOpen !== open) {
      wasOpen = open;
      if (!open) {
        // Release keyboard focus synchronously before the WebView makes
        // the drawer inert. A fast second Ctrl+O must reach the window.
        if (document.activeElement && drawer.contains(document.activeElement)) document.activeElement.blur();
        ctx.skins?.applyDraft();
      }
      drawer.inert = !open;
      drawer.setAttribute('aria-hidden', String(!open));
      toggleBtn.setAttribute('aria-expanded', String(open));
      toggleBtn.classList.toggle('is-open', open);
      if (open) {
        syncLocation();
        renderDebug();
      } else if (searchInput.value) clearSearch();
      playSound(open ? 'UI/overlay-pop-in' : 'UI/overlay-pop-out');
    } else if (open && s.locale !== lastLocale) renderDebug();

    const previousSource = lastSource;
    const skipHidden = $('quick-skip').hidden;
    renderSource(s);
    background.onState(s);
    if (scoreboardSwitch.checked !== s.scoreboard) scoreboardSwitch.checked = s.scoreboard;

    if (lastAspectChoice !== s.aspectChoice || lastDetectedAspect !== s.detectedAspect || s.locale !== lastLocale) {
      aspectSelect.value = s.aspectChoice;
      lastAspectChoice = s.aspectChoice;
      lastDetectedAspect = s.detectedAspect;
      const key = s.aspectChoice !== 'auto' ? 'settings.followAspect'
        : s.detectedAspect ? 'settings.gameAspect' : 'settings.fallbackAspect';
      $('aspect-follow').textContent = window.I18N.t(key, { ratio: s.detectedAspect });
    }

    if (lastCanvasAspect !== s.aspectRatio) {
      lastCanvasAspect = s.aspectRatio;
      previewHeightSelect.replaceChildren(...PREVIEW_HEIGHTS.map(height =>
        new Option(`${frameWidth(s.aspectRatio, height)} × ${height}`, height)));
    }
    if (previewHeightSelect.value !== String(s.previewHeight)) previewHeightSelect.value = String(s.previewHeight);
    if (stableSkinSourceSelect.value !== s.stableSkinSource) stableSkinSourceSelect.value = s.stableSkinSource;
    const activeMode = s.open ? s.textureMode : requestedTextureMode(s);
    if (lastTextureMode !== activeMode || lastTextureChoice !== s.textureChoice || s.locale !== lastLocale) {
      lastTextureMode = activeMode;
      lastTextureChoice = s.textureChoice;
      textureSelect.value = s.textureChoice;
      $('texture-follow').textContent = s.textureChoice === 'auto'
        ? window.I18N.t('settings.textureFollow', { mode: activeMode === 'hd' ? 'HD' : 'SD' })
        : window.I18N.t('settings.followAspect');
    }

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
      $('stable-skin-source-row').hidden = lazerHud;
    }
    // 计分模式：选中态（值不变不写 DOM——store 每 tick 广播）。
    const mode = s.scoreMode === 'v2' || s.scoreMode === 'lazer' ? s.scoreMode : 'v1';
    const resetScore = $('score-mode-reset');
    const original = mode === s.originalScoreMode;
    if (resetScore.disabled !== original) resetScore.disabled = original;
    if (mode !== lastScoreMode) {
      lastScoreMode = mode;
      for (const b of scoreModeGroup.querySelectorAll('[data-mode]')) {
        b.classList.toggle('is-active', b.dataset.mode === mode);
        b.setAttribute('aria-pressed', String(b.dataset.mode === mode));
      }
    }
    renderSkip(s);
    if (lastLazerHud !== lazerHud || lastMeterMode !== s.scoreMeter) {
      scoreMeterSize.disabled = lazerHud || s.scoreMeter === 'off';
    }
    if (lastLazerHud !== lazerHud || s.locale !== lastLocale || lastMeterMode !== s.scoreMeter) {
      const sizeHint = $('lazer-meter-size-hint');
      sizeHint.hidden = !scoreMeterSize.disabled;
      sizeHint.textContent = sizeHint.hidden ? '' : window.I18N.t(lazerHud ? 'meter.lazerSize' : 'meter.enableSize');
      if (sizeHint.hidden) scoreMeterSize.removeAttribute('aria-describedby');
      else scoreMeterSize.setAttribute('aria-describedby', sizeHint.id);
    }
    const refreshSearch = s.locale !== lastLocale || lastLazerHud !== lazerHud || lastMeterMode !== s.scoreMeter
      || previousSource !== lastSource || skipHidden !== $('quick-skip').hidden;
    if (lastLazerHud !== lazerHud) {
      lastLazerHud = lazerHud;
      scoreMeter.disabled = lazerHud;
      progressBar.disabled = lazerHud;
      $('lazer-hud-hint').hidden = !lazerHud;
      for (const control of [scoreMeter, progressBar]) {
        if (lazerHud) {
          control.setAttribute('aria-describedby', 'lazer-hud-hint');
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
    }
    if (refreshSearch && searchInput.value.trim()) applySearch();
  },
};
