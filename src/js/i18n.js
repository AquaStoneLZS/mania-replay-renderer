// Minimal i18n runtime: locale pick + data-i18n scan, following the
// osu-skin-configurator dialect (per-locale flat keys, _name meta).
// zh-CN is the base locale — unknown keys fall back to it, then to the key
// itself.
(function () {
  const { invoke } = window.__TAURI__.core;

  const I18N = {
    locale: "zh-CN",
    t(key, vars) {
      // Not `this`: callers also use it detached (`const t = I18N.t`).
      const table = window.LOCALES[I18N.locale] || window.LOCALES["zh-CN"] || {};
      let text = table[key] ?? window.LOCALES["zh-CN"]?.[key] ?? key;
      if (vars) {
        for (const [k, v] of Object.entries(vars)) {
          text = text.replaceAll(`{${k}}`, v);
        }
      }
      return text;
    },
    async detect() {
      // Saved preference wins; otherwise follow the browser locale when we
      // have a table for it, else zh-CN (the base language).
      try {
        const res = await invoke("config_load");
        const saved = res.data?.locale;
        if (saved && window.LOCALES[saved]) {
          this.locale = saved;
          return;
        }
      } catch (e) {
        /* config unreadable — fall through to detection */
      }
      // "en-US" / "en-GB" fall back to their language's table ("en").
      const nav = navigator.language;
      const base = nav.split("-")[0];
      this.locale = window.LOCALES[nav] ? nav : window.LOCALES[base] ? base : "zh-CN";
    },
    apply(root) {
      (root || document).querySelectorAll("[data-i18n]").forEach((el) => {
        el.textContent = this.t(el.dataset.i18n);
      });
      document.documentElement.lang = this.locale;
    },
    async set(locale) {
      if (window.LOCALES[locale]) {
        this.locale = locale;
        this.apply();
        const res = await invoke("config_save", { patch: { locale } });
        if (!res?.success) {
          throw new Error(res?.error || I18N.t("error.configSave"));
        }
      }
    },
  };

  window.I18N = I18N;
})();
