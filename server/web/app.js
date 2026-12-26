(() => {
  'use strict';

  const MAX_FILE_BYTES = 48 * 1024 * 1024;
  const MAX_IGNORE_REGIONS = 16;
  const SVG_NS = 'http://www.w3.org/2000/svg';
  const STORAGE = {
    lang: 'rumi.lang',
    theme: 'rumi.theme',
    token: 'rumi.token',
    ignore: 'rumi.ignore',
    layout: 'rumi.layout',
    showBoxes: 'rumi.showBoxes',
    formula: 'rumi.formula',
    withQr: 'rumi.withQr',
    ignoreRegions: 'rumi.ignoreRegions',
  };

  const I18N = {
    zh: {
      tabOcr: '识别 / 批量',
      tabTranslate: '翻译',
      tabQr: '二维码',
      sendTranslateBtn: '发送到翻译',
      trTitle: '翻译',
      trFromLabel: '源语言',
      trToLabel: '目标语言',
      trEngineLabel: '引擎',
      trPolishLabel: '中文润色',
      trRunBtn: '翻译',
      trRunningBtn: '翻译中…',
      trSourceLabel: '原文',
      trSourcePh: '输入或粘贴要翻译的文本…',
      trResultLabel: '译文',
      trResultPh: '译文将显示在这里',
      trDocTitle: '文档翻译',
      trDocHint: '上传 PDF / DOCX / EPUB / TXT / MD / HTML 等文档，服务端输出双语 Markdown 并自动下载。',
      trDocBtn: '选择文档并翻译',
      trDocDone: '文档翻译完成：{u} 单元 · {ms} ms',
      trLayoutInline: '段落对照',
      trLayoutPage: '页面交替',
      trLayoutOnly: '仅译文',
      trModelsTitle: '离线语言包',
      trModelInstalled: '已安装',
      trModelInstall: '安装',
      trModelInstalling: '安装中…',
      trModelRemove: '删除',
      srvTrTitle: '翻译服务配置',
      srvTrDeeplxLabel: 'DeepLX URL',
      srvTrDeeplKeyLabel: 'DeepL API Key（留空保留）',
      srvTrOpenaiBaseLabel: 'OpenAI Base URL',
      srvTrOpenaiKeyLabel: 'OpenAI API Key（留空保留）',
      srvTrOpenaiModelLabel: 'OpenAI 模型',
      srvTrGlossaryLabel: '术语表（每行 原文 = 译文）',
      tabPlugins: '插件',
      tabSettings: '设置与日志',
      dropOverlayTitle: '释放以上传图片或 PDF',
      dropOverlaySub: '支持多图 / PDF 拖拽上传与 Ctrl+V 粘贴截图',
      statusRefreshTitle: '点击刷新服务状态',
      statusOffline: '服务不可达',
      tokenBtnTitle: '打开设置与 Token',
      langToggleTitle: 'Switch to English',
      themeToggleTitle: '切换主题',
      authBannerMsg: '服务端开启了 Token 鉴权，请前往“设置与日志”填写 Bearer Token。',
      authGotoBtn: '去填写',
      dropTitle: '拖入图片或 PDF、点击选择，或按 Ctrl+V 粘贴截图',
      dropSub: '支持 PNG / JPG / WebP / PDF，批量顺序识别（单文件 ≤ 48 MiB）',
      pickBtn: '选择文件',
      runCurrentBtn: '识别当前',
      rerunCurrentBtn: '重新识别',
      runAllBtn: '识别全部',
      stopBtn: '停止',
      clearBtn: '清空',
      layoutByLine: '按行',
      layoutMergePara: '合并段落',
      layoutNaturalPara: '自然分段',
      layoutMultiCol: '多栏',
      formulaToggle: '公式 LaTeX',
      withQrToggle: '附带扫码',
      ignoreRulesBtn: '忽略规则',
      toolLocate: '定位',
      toolCrop: '划选裁剪',
      toolIgnore: '忽略区域',
      showBoxes: '显示识别框',
      clearRegionsBtn: '清空红框',
      cropCopyBtn: '复制裁剪图',
      cropDlBtn: '下载 PNG',
      cropOcrBtn: '仅识别此区域',
      cancelBtn: '取消',
      hintLocate: '点击框或行号可双向定位',
      hintCrop: '在预览图上拖拽框选裁剪区域',
      hintIgnore: '拖拽绘制红框（识别前像素置白），点 × 删除',
      queueTitle: '任务队列',
      viewLines: '逐行',
      viewPlain: '纯文本',
      copyAllBtn: '复制全部',
      exportTxtBtn: '导出 TXT',
      exportMdBtn: '导出 MD',
      exportDualPdfBtn: '双层 PDF',
      exportAllTxtBtn: '全部 TXT',
      exportAllMdBtn: '全部 MD',
      qrDetectedTitle: '检测到二维码：',
      openLink: '打开链接',
      ignoreLabel: '忽略规则（每行一条正则，整行匹配即剔除）',
      tokenLabel: '访问 Token（Bearer 鉴权，仅存本地浏览器）',
      tokenPlaceholder: '服务端未开启鉴权可留空',
      tokenHint: '修改布局或忽略规则后，点击“识别当前”即可按新规则重新识别。',
      tokenHintRequired: '服务端已开启 Token 鉴权，请填写并保存 Token。',
      showBtn: '显示',
      hideBtn: '隐藏',
      saveBtn: '保存',
      emptyTitle: '等待图片或 PDF 输入',
      emptySub: '粘贴截图（Ctrl+V）、拖放或选择文件后自动开始离线识别',
      loadingText: '正在识别中…',
      plainEditedNote: '纯文本视图已手动修改，复制与导出将采用此内容。',
      plainResetBtn: '恢复自识别行',
      noTextLines: '未识别到文字',
      copyBtn: '复制',
      copied: '已复制到剪贴板',
      copyFailed: '复制失败，请手动选中复制',
      cropCopied: '裁剪图像已复制到剪贴板',
      cropCopyFallback: '当前浏览器环境不支持图片剪贴板，已改为下载 PNG',
      regionsLimit: '忽略区域最多 16 个，请先删除再添加',
      regionsChip: '红框 {n}/16',
      tokenSaved: 'Token 已保存到本地浏览器',
      tokenCleared: 'Token 已清除',
      fileTooLarge: '{name} 超过 48 MiB 上限，已跳过',
      unsupportedFile: '{name} 不是支持的图像或 PDF 文件',
      authFailed: 'Token 校验失败（HTTP 401），请前往“设置与日志”填写正确 Token。',
      payloadTooLarge: '请求体过大（HTTP 413）',
      networkError: '网络请求失败：{msg}',
      stopped: '已停止后续识别任务',
      statusPending: '等待中',
      statusRunning: '识别中…',
      statusError: '失败',
      statusDone: '{n} 行',
      statLines: '{n} 行',
      statIgnored: '已忽略 {n}',
      statBadRegex: '坏正则 {n}',
      badRegexWarn: '以下忽略正则编译失败，已跳过：{list}',
      queueSummary: '完成 {done}/{total}',
      removeTitle: '移除此项',
      exported: '已导出 {name}',
      dualPdfDone: '双层 PDF 已导出（写入 {w} 行 / 跳过 {s} 行）',
      dualPdfNeedDone: '请先完成至少一张图片识别，或选中一个 PDF 文件',
      noDoneExport: '当前没有可导出的识别结果',
      pageLabel: '第 {n} 页',
      srcText: '文字层',
      srcOcr: 'OCR',
      qrScanTitle: '扫码识别',
      qrPickBtn: '选择图片扫码',
      qrDropHint: '拖入二维码图片、点击选择，或在本页按 Ctrl+V 粘贴',
      qrNoCode: '未在图片中检测到二维码',
      qrMakeTitle: '生成二维码',
      qrMakeBtn: '生成',
      qrTextLabel: '文本或 URL',
      qrTextPlaceholder: '输入要编码的文本或网址…',
      qrScaleLabel: '模块大小',
      qrDownloadBtn: '下载 PNG',
      qrEmptyText: '请输入要编码的文本',
      pluginsTitle: '插件 / 引擎切换',
      refreshBtn: '刷新',
      switchNativeBtn: '切回原生引擎',
      pluginGlobalTitle: '全局选项（global_options）',
      pluginLocalTitle: '会话选项（local_options）',
      pluginSaveBtn: '保存配置',
      pluginActivateBtn: '保存并切换为此引擎',
      pluginNoList: 'plugins/ 目录下暂无可用插件',
      pluginNoFields: '（无选项）',
      pluginLoaded: '已读取 {name}（组：{group}）',
      pluginSaved: '已保存 {name} 的配置',
      pluginActivated: '已切换到插件引擎 {name}',
      pluginSwitchedNative: '已切回 native 引擎',
      srvSettingsTitle: '服务端配置（config.toml 同步）',
      reloadBtn: '重新加载',
      saveToServerBtn: '保存到服务端',
      srvLayoutLabel: '默认排版策略',
      srvLangLabel: '默认语言（插件 / 界面）',
      srvThemeLabel: '服务端默认主题',
      srvFormulaLabel: '默认开启公式识别模式（LaTeX）',
      srvIgnoreRulesLabel: '默认忽略规则（每行一条正则）',
      srvRegionsInfo: '服务端红框：{srv} 个 · 当前浏览器红框：{loc} 个',
      syncRegionsBtn: '将本地红框同步到服务端',
      clearSrvRegionsBtn: '清空服务端红框',
      srvSaved: '已保存到服务端 config.toml',
      themeLightShort: '浅色',
      themeDarkShort: '深色',
      localSettingsTitle: '浏览器本地设置',
      localHint: '识别页的红框忽略区域与排版选项实时保存在当前浏览器 localStorage。',
      logsTitle: '运行日志',
      logsDlBtn: '下载 rumi.log',
      logsEmpty: '（暂无日志）',
      themeAuto: '主题：跟随系统',
      themeLight: '主题：浅色',
      themeDark: '主题：深色',
    },
    en: {
      tabOcr: 'OCR / Batch',
      tabTranslate: 'Translate',
      tabQr: 'QR Code',
      sendTranslateBtn: 'Translate',
      trTitle: 'Translate',
      trFromLabel: 'From',
      trToLabel: 'To',
      trEngineLabel: 'Engine',
      trPolishLabel: 'ZH Polish',
      trRunBtn: 'Translate',
      trRunningBtn: 'Translating…',
      trSourceLabel: 'Source',
      trSourcePh: 'Enter or paste text to translate…',
      trResultLabel: 'Result',
      trResultPh: 'Translation appears here',
      trDocTitle: 'Document Translation',
      trDocHint: 'Upload PDF / DOCX / EPUB / TXT / MD / HTML; server returns bilingual Markdown.',
      trDocBtn: 'Pick & Translate',
      trDocDone: 'Done: {u} units · {ms} ms',
      trLayoutInline: 'Inline',
      trLayoutPage: 'Page Alt',
      trLayoutOnly: 'Target Only',
      trModelsTitle: 'Offline Language Packs',
      trModelInstalled: 'Installed',
      trModelInstall: 'Install',
      trModelInstalling: 'Installing…',
      trModelRemove: 'Remove',
      srvTrTitle: 'Translation Settings',
      srvTrDeeplxLabel: 'DeepLX URL',
      srvTrDeeplKeyLabel: 'DeepL API Key (blank keeps existing)',
      srvTrOpenaiBaseLabel: 'OpenAI Base URL',
      srvTrOpenaiKeyLabel: 'OpenAI API Key (blank keeps existing)',
      srvTrOpenaiModelLabel: 'OpenAI Model',
      srvTrGlossaryLabel: 'Glossary (one src = dst per line)',
      tabPlugins: 'Plugins',
      tabSettings: 'Settings & Logs',
      dropOverlayTitle: 'Drop images or PDFs',
      dropOverlaySub: 'Multi-file drag & drop and Ctrl+V paste supported',
      statusRefreshTitle: 'Click to refresh server status',
      statusOffline: 'Server unreachable',
      tokenBtnTitle: 'Open Settings & Token',
      langToggleTitle: '切换为中文',
      themeToggleTitle: 'Cycle theme',
      authBannerMsg: 'Server requires Token auth. Configure Bearer Token in Settings & Logs.',
      authGotoBtn: 'Configure',
      dropTitle: 'Drop images or PDFs, click to pick, or press Ctrl+V',
      dropSub: 'PNG / JPG / WebP / PDF, sequential batch OCR (≤ 48 MiB each)',
      pickBtn: 'Select Files',
      runCurrentBtn: 'Recognize',
      rerunCurrentBtn: 'Re-run',
      runAllBtn: 'Run All',
      stopBtn: 'Stop',
      clearBtn: 'Clear',
      layoutByLine: 'By Line',
      layoutMergePara: 'Merge Para',
      layoutNaturalPara: 'Natural Para',
      layoutMultiCol: 'Multi-Col',
      formulaToggle: 'Formula LaTeX',
      withQrToggle: 'Scan QR',
      ignoreRulesBtn: 'Ignore Rules',
      toolLocate: 'Locate',
      toolCrop: 'Crop',
      toolIgnore: 'Ignore Area',
      showBoxes: 'Show boxes',
      clearRegionsBtn: 'Clear boxes',
      cropCopyBtn: 'Copy Crop',
      cropDlBtn: 'Save PNG',
      cropOcrBtn: 'OCR Crop',
      cancelBtn: 'Cancel',
      hintLocate: 'Click box or line index to highlight',
      hintCrop: 'Drag a rectangle to crop',
      hintIgnore: 'Drag red boxes (whited out before OCR); click × to delete',
      queueTitle: 'Queue',
      viewLines: 'Lines',
      viewPlain: 'Plain Text',
      copyAllBtn: 'Copy All',
      exportTxtBtn: 'Export TXT',
      exportMdBtn: 'Export MD',
      exportDualPdfBtn: 'Dual PDF',
      exportAllTxtBtn: 'All TXT',
      exportAllMdBtn: 'All MD',
      qrDetectedTitle: 'QR codes detected:',
      openLink: 'Open',
      ignoreLabel: 'Ignore rules (one regex per line; matching lines are dropped)',
      tokenLabel: 'Access Token (Bearer auth, stored locally)',
      tokenPlaceholder: 'Leave blank if auth is disabled',
      tokenHint: 'After changing layout or ignore rules, click Re-run.',
      tokenHintRequired: 'Server requires Token auth. Enter and save your token.',
      showBtn: 'Show',
      hideBtn: 'Hide',
      saveBtn: 'Save',
      emptyTitle: 'Ready for an image or PDF',
      emptySub: 'Paste a screenshot (Ctrl+V), drag and drop, or select files',
      loadingText: 'Recognizing…',
      plainEditedNote: 'Plain text was edited manually. Copy and export use this text.',
      plainResetBtn: 'Restore from lines',
      noTextLines: 'No text detected',
      copyBtn: 'Copy',
      copied: 'Copied to clipboard',
      copyFailed: 'Copy failed; copy manually',
      cropCopied: 'Cropped image copied',
      cropCopyFallback: 'Image clipboard unavailable over HTTP; downloaded PNG instead',
      regionsLimit: 'Maximum 16 ignore regions',
      regionsChip: 'Masks {n}/16',
      tokenSaved: 'Token saved locally',
      tokenCleared: 'Token cleared',
      fileTooLarge: '{name} exceeds 48 MiB limit',
      unsupportedFile: '{name} is not a supported image or PDF',
      authFailed: 'Token rejected (HTTP 401). Set Bearer Token in Settings & Logs.',
      payloadTooLarge: 'Payload too large (HTTP 413)',
      networkError: 'Network error: {msg}',
      stopped: 'Batch stopped',
      statusPending: 'Pending',
      statusRunning: 'Running…',
      statusError: 'Failed',
      statusDone: '{n} lines',
      statLines: '{n} lines',
      statIgnored: 'Ignored {n}',
      statBadRegex: 'Bad regex {n}',
      badRegexWarn: 'Invalid ignore regex skipped: {list}',
      queueSummary: 'Done {done}/{total}',
      removeTitle: 'Remove item',
      exported: 'Exported {name}',
      dualPdfDone: 'Dual PDF exported (written {w} / skipped {s})',
      dualPdfNeedDone: 'Complete at least one image OCR or select a PDF first',
      noDoneExport: 'No completed results to export',
      pageLabel: 'Page {n}',
      srcText: 'Text layer',
      srcOcr: 'OCR',
      qrScanTitle: 'Scan QR Code',
      qrPickBtn: 'Pick Image',
      qrDropHint: 'Drop QR image, click to pick, or press Ctrl+V here',
      qrNoCode: 'No QR code found',
      qrMakeTitle: 'Generate QR Code',
      qrMakeBtn: 'Generate',
      qrTextLabel: 'Text or URL',
      qrTextPlaceholder: 'Enter text or URL…',
      qrScaleLabel: 'Module size',
      qrDownloadBtn: 'Download PNG',
      qrEmptyText: 'Enter text first',
      pluginsTitle: 'Plugins / Engine',
      refreshBtn: 'Refresh',
      switchNativeBtn: 'Switch to Native',
      pluginGlobalTitle: 'Global options',
      pluginLocalTitle: 'Local options',
      pluginSaveBtn: 'Save Options',
      pluginActivateBtn: 'Save & Activate',
      pluginNoList: 'No plugins found in plugins/',
      pluginNoFields: '(none)',
      pluginLoaded: 'Loaded {name} (group: {group})',
      pluginSaved: 'Saved options for {name}',
      pluginActivated: 'Activated plugin {name}',
      pluginSwitchedNative: 'Switched back to native engine',
      srvSettingsTitle: 'Server Settings (config.toml sync)',
      reloadBtn: 'Reload',
      saveToServerBtn: 'Save to Server',
      srvLayoutLabel: 'Default layout',
      srvLangLabel: 'Default language',
      srvThemeLabel: 'Server default theme',
      srvFormulaLabel: 'Enable formula LaTeX by default',
      srvIgnoreRulesLabel: 'Default ignore rules (one regex per line)',
      srvRegionsInfo: 'Server masks: {srv} · Local masks: {loc}',
      syncRegionsBtn: 'Sync local masks to server',
      clearSrvRegionsBtn: 'Clear server masks',
      srvSaved: 'Saved to server config.toml',
      themeLightShort: 'Light',
      themeDarkShort: 'Dark',
      localSettingsTitle: 'Browser Local Settings',
      localHint: 'Local mask regions and layout options persist in browser localStorage.',
      logsTitle: 'Run Logs',
      logsDlBtn: 'Download rumi.log',
      logsEmpty: '(empty)',
      themeAuto: 'Theme: System',
      themeLight: 'Theme: Light',
      themeDark: 'Theme: Dark',
    },
  };

  function readStorage(key, fallback) {
    try {
      const val = localStorage.getItem(key);
      return val === null ? fallback : val;
    } catch {
      return fallback;
    }
  }

  function writeStorage(key, value) {
    try {
      if (value === null || value === '') localStorage.removeItem(key);
      else localStorage.setItem(key, value);
    } catch { /* ignore */ }
  }

  function loadRegions() {
    try {
      const raw = JSON.parse(readStorage(STORAGE.ignoreRegions, '[]'));
      if (!Array.isArray(raw)) return [];
      return raw
        .filter((r) => Array.isArray(r) && r.length === 4 && r.every((n) => Number.isFinite(n)))
        .slice(0, MAX_IGNORE_REGIONS);
    } catch {
      return [];
    }
  }

  const state = {
    tab: 'ocr',
    lang: readStorage(STORAGE.lang, 'zh') === 'en' ? 'en' : 'zh',
    theme: ['auto', 'light', 'dark'].includes(readStorage(STORAGE.theme, 'auto'))
      ? readStorage(STORAGE.theme, 'auto')
      : 'auto',
    layout: ['by_line', 'merge_para', 'natural_para', 'multi_col'].includes(readStorage(STORAGE.layout, 'by_line'))
      ? readStorage(STORAGE.layout, 'by_line')
      : 'by_line',
    showBoxes: readStorage(STORAGE.showBoxes, '1') !== '0',
    formula: readStorage(STORAGE.formula, '0') === '1',
    withQr: readStorage(STORAGE.withQr, '0') === '1',
    token: readStorage(STORAGE.token, ''),
    ignoreText: readStorage(STORAGE.ignore, ''),
    ignoreRegions: loadRegions(),
    tool: 'locate',
    viewMode: 'lines',
    items: [],
    nextId: 1,
    activeId: null,
    selectedLineIdx: null,
    batchRunning: false,
    stopRequested: false,
    abortCtrl: null,
    tokenAuthRequired: false,
    dragDepth: 0,
    // drawing state
    drawing: null, // {x0, y0, x1, y1} in natural px
    cropRect: null, // {x0, y0, x1, y1} in natural px
    // QR state
    qrScanUrl: null,
    qrMakeBlob: null,
    qrMakeUrl: null,
    // Plugins state
    pluginList: [],
    pluginLoaded: null,
    pluginGlobalValues: {},
    pluginLocalValues: {},
    // Server settings cache
    srvRegions: [],
  };

  const $ = (id) => document.getElementById(id);

  function t(key, vars) {
    const dict = I18N[state.lang] || I18N.zh;
    let s = dict[key] || I18N.zh[key] || key;
    if (vars) {
      for (const [k, v] of Object.entries(vars)) s = s.replace(`{${k}}`, String(v));
    }
    return s;
  }

  function showToast(msg, kind = '') {
    const el = document.createElement('div');
    el.className = 'toast' + (kind ? ` ${kind}` : '');
    el.textContent = msg;
    $('toast-container').appendChild(el);
    setTimeout(() => el.remove(), 2800);
  }

  function authHeaders(extra = {}) {
    const h = { ...extra };
    if (state.token) h['Authorization'] = `Bearer ${state.token}`;
    return h;
  }

  async function apiFetch(url, opts = {}) {
    const headers = authHeaders(opts.headers || {});
    const resp = await fetch(url, { ...opts, headers });
    if (resp.status === 401) {
      state.tokenAuthRequired = true;
      updateAuthIndicators();
    }
    return resp;
  }

  function updateAuthIndicators() {
    const missing = state.tokenAuthRequired && !state.token;
    $('token-dot').hidden = !missing;
    $('auth-alert-bar').hidden = !missing;
    $('token-hint').textContent = missing ? t('tokenHintRequired') : t('tokenHint');
    $('token-hint').style.color = missing ? 'var(--warning)' : '';
  }

  function formatBytes(bytes) {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  }

  function formatUptime(sec) {
    const s = Math.max(0, Math.floor(sec || 0));
    if (s < 60) return `${s}s`;
    if (s < 3600) return `${Math.floor(s / 60)}m`;
    return `${(s / 3600).toFixed(1)}h`;
  }

  function isSafeHttpUrl(text) {
    try {
      const u = new URL(text.trim());
      return u.protocol === 'http:' || u.protocol === 'https:';
    } catch {
      return false;
    }
  }

  function parseIgnoreRules() {
    return state.ignoreText.split(/\r?\n/).map((s) => s.trim()).filter(Boolean);
  }

  function getActiveItem() {
    return state.items.find((it) => it.id === state.activeId) || null;
  }

  function itemText(item) {
    if (!item) return '';
    if (item.plainOverride !== null && item.plainOverride !== undefined) return item.plainOverride;
    return (item.lines || []).map((l) => l.text).join(state.layout === 'multi_col' ? '\n\n' : '\n');
  }

  function fallbackCopyText(text) {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.setAttribute('readonly', '');
    ta.style.cssText = 'position:fixed;top:-9999px;left:-9999px;opacity:0';
    document.body.appendChild(ta);
    ta.focus();
    ta.select();
    let ok = false;
    try { ok = document.execCommand('copy'); } catch { ok = false; }
    ta.remove();
    return ok;
  }

  async function copyText(text) {
    if (!text) return;
    if (window.isSecureContext && navigator.clipboard && navigator.clipboard.writeText) {
      try {
        await navigator.clipboard.writeText(text);
        showToast(t('copied'), 'success');
        return;
      } catch { /* fallback */ }
    }
    const ok = fallbackCopyText(text);
    showToast(ok ? t('copied') : t('copyFailed'), ok ? 'success' : 'error');
  }

  function downloadBlob(blob, filename) {
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = filename;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    showToast(t('exported', { name: filename }), 'success');
  }

  function safeStem(name) {
    return (name || 'rumi-ocr').replace(/\.[^.]+$/, '').replace(/[^\w\u4e00-\u9fa5.-]+/g, '_') || 'rumi-ocr';
  }

  function applyTheme() {
    document.documentElement.setAttribute('data-theme', state.theme);
    const icons = { auto: '◐', light: '☀', dark: '☾' };
    const titles = { auto: t('themeAuto'), light: t('themeLight'), dark: t('themeDark') };
    $('theme-icon').textContent = icons[state.theme] || '◐';
    $('theme-btn').title = titles[state.theme] || t('themeToggleTitle');
  }

  function applyI18n() {
    document.documentElement.lang = state.lang === 'en' ? 'en' : 'zh-CN';
    $('lang-btn').textContent = state.lang === 'en' ? '中' : 'EN';
    document.querySelectorAll('[data-i18n]').forEach((el) => {
      el.textContent = t(el.getAttribute('data-i18n'));
    });
    document.querySelectorAll('[data-i18n-title]').forEach((el) => {
      el.title = t(el.getAttribute('data-i18n-title'));
    });
    document.querySelectorAll('[data-i18n-placeholder]').forEach((el) => {
      el.placeholder = t(el.getAttribute('data-i18n-placeholder'));
    });
    $('token-vis-btn').textContent = $('token-input').type === 'password' ? t('showBtn') : t('hideBtn');
    updateAuthIndicators();
    applyTheme();
    renderAll();
  }

  function switchTab(tab) {
    state.tab = tab;
    document.querySelectorAll('.nav-tab').forEach((btn) => {
      const active = btn.getAttribute('data-tab') === tab;
      btn.classList.toggle('active', active);
      btn.setAttribute('aria-selected', active ? 'true' : 'false');
    });
    for (const name of ['ocr', 'translate', 'qr', 'plugins', 'settings']) {
      $(`tab-${name}`).hidden = name !== tab;
    }
    if (tab === 'translate') loadTranslateModels();
    if (tab === 'plugins') loadPluginsList();
    if (tab === 'settings') {
      loadServerSettings();
      loadLogs();
    }
  }

  async function refreshStatus() {
    try {
      const resp = await fetch('/api', { cache: 'no-store' });
      if (!resp.ok) throw new Error(`HTTP ${resp.status}`);
      const data = await resp.json();
      state.tokenAuthRequired = Boolean(data.token_auth);
      $('status-btn').classList.remove('offline');
      $('status-btn').classList.add('online');
      $('status-lock').hidden = !state.tokenAuthRequired;
      $('status-text').textContent = `${data.engine || 'native'} · ${formatUptime(data.uptime_s)}`;
      updateAuthIndicators();
    } catch {
      $('status-btn').classList.remove('online');
      $('status-btn').classList.add('offline');
      $('status-text').textContent = t('statusOffline');
    }
  }

  function readFileAsBase64(file) {
    return new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => {
        const res = String(reader.result || '');
        const idx = res.indexOf(',');
        resolve(idx >= 0 ? res.slice(idx + 1) : res);
      };
      reader.onerror = () => reject(reader.error || new Error('FileReader error'));
      reader.readAsDataURL(file);
    });
  }

  function makePasteName() {
    const d = new Date();
    const p = (n) => String(n).padStart(2, '0');
    return `paste-${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}.png`;
  }

  function isPdfFile(file) {
    return file.type === 'application/pdf' || /\.pdf$/i.test(file.name || '');
  }

  function isImageFile(file) {
    return (file.type && file.type.startsWith('image/')) || /\.(png|jpe?g|webp|bmp|gif|tiff?)$/i.test(file.name || '');
  }

  function addFiles(fileList) {
    const files = Array.from(fileList || []);
    if (files.length === 0) return;

    const addedIds = [];
    for (const file of files) {
      const pdf = isPdfFile(file);
      if (!pdf && !isImageFile(file)) {
        showToast(t('unsupportedFile', { name: file.name || 'file' }), 'error');
        continue;
      }
      if (file.size > MAX_FILE_BYTES) {
        showToast(t('fileTooLarge', { name: file.name || 'file' }), 'error');
        continue;
      }
      const id = state.nextId++;
      const url = pdf ? null : URL.createObjectURL(file);
      state.items.push({
        id,
        name: file.name || (pdf ? `document-${id}.pdf` : `image-${id}.png`),
        isPdf: pdf,
        size: file.size,
        file,
        url,
        naturalWidth: 0,
        naturalHeight: 0,
        status: 'pending',
        lines: [],
        pages: [],
        qr: [],
        ignored: 0,
        badRegex: [],
        elapsedMs: null,
        error: null,
        plainOverride: null,
      });
      addedIds.push(id);
    }

    if (addedIds.length === 0) return;
    if (addedIds.length === 1 || state.activeId === null) {
      state.activeId = addedIds[0];
      state.selectedLineIdx = null;
      state.cropRect = null;
    }
    renderAll();
    if (!state.batchRunning) runQueueByIds(addedIds);
  }

  function removeItem(id) {
    const idx = state.items.findIndex((it) => it.id === id);
    if (idx < 0) return;
    const [item] = state.items.splice(idx, 1);
    if (item.status === 'running' && state.abortCtrl) state.abortCtrl.abort();
    if (item.url) URL.revokeObjectURL(item.url);
    if (state.activeId === id) {
      const next = state.items[idx] || state.items[idx - 1] || null;
      state.activeId = next ? next.id : null;
      state.selectedLineIdx = null;
      state.cropRect = null;
    }
    renderAll();
  }

  function clearAll() {
    if (state.abortCtrl) {
      state.stopRequested = true;
      state.abortCtrl.abort();
    }
    for (const item of state.items) {
      if (item.url) URL.revokeObjectURL(item.url);
    }
    state.items = [];
    state.activeId = null;
    state.selectedLineIdx = null;
    state.cropRect = null;
    renderAll();
  }

  async function runSingleOcr(item) {
    item.status = 'running';
    item.error = null;
    renderAll();

    const ctrl = new AbortController();
    state.abortCtrl = ctrl;
    const startMs = performance.now();

    try {
      const b64 = await readFileAsBase64(item.file);
      if (ctrl.signal.aborted) throw new DOMException('Aborted', 'AbortError');
      const payload = {
        base64: b64,
        filename: item.name,
        layout: state.layout,
        ignore: parseIgnoreRules(),
        formula: state.formula,
        ignore_regions: state.ignoreRegions,
        with_qr: state.withQr,
      };
      const resp = await apiFetch('/api/ocr', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
        signal: ctrl.signal,
      });

      if (resp.status === 401) {
        item.status = 'error';
        item.error = t('authFailed');
        state.stopRequested = true;
        return;
      }
      if (resp.status === 413) {
        item.status = 'error';
        item.error = t('payloadTooLarge');
        return;
      }
      if (!resp.ok) {
        item.status = 'error';
        item.error = `HTTP ${resp.status}`;
        return;
      }
      const data = await resp.json();
      if (data.code !== 100) {
        item.status = 'error';
        item.error = typeof data.data === 'string' ? data.data : JSON.stringify(data.data);
        return;
      }

      const normLine = (l) => ({
        text: String(l.text ?? ''),
        box: Array.isArray(l.box) ? l.box : [[0, 0], [0, 0], [0, 0], [0, 0]],
        score: Number.isFinite(l.score) ? Number(l.score) : 1.0,
      });

      item.status = 'done';
      item.lines = Array.isArray(data.data) ? data.data.map(normLine) : [];
      item.pages = Array.isArray(data.pages)
        ? data.pages.map((p) => ({
            page: Number(p.page || 0),
            source: p.source === 'text' ? 'text' : 'ocr',
            count: Number(p.count || 0),
            lines: Array.isArray(p.lines) ? p.lines.map(normLine) : [],
          }))
        : [];
      item.qr = Array.isArray(data.qr) ? data.qr.map(String) : [];
      item.ignored = Number(data.ignored || 0);
      item.badRegex = Array.isArray(data.bad_regex) ? data.bad_regex.map(String) : [];
      item.elapsedMs = Math.round(performance.now() - startMs);
      item.plainOverride = null;
      if (state.activeId === item.id) state.selectedLineIdx = null;
    } catch (err) {
      if (err && err.name === 'AbortError') {
        item.status = 'pending';
        return;
      }
      item.status = 'error';
      item.error = t('networkError', { msg: err && err.message ? err.message : String(err) });
    } finally {
      if (state.abortCtrl === ctrl) state.abortCtrl = null;
    }
  }

  async function runQueueByIds(ids) {
    if (state.batchRunning || ids.length === 0) return;
    state.batchRunning = true;
    state.stopRequested = false;
    renderControls();
    try {
      for (const id of ids) {
        if (state.stopRequested) break;
        const item = state.items.find((it) => it.id === id);
        if (!item) continue;
        await runSingleOcr(item);
        renderAll();
      }
    } finally {
      state.batchRunning = false;
      state.abortCtrl = null;
      if (state.stopRequested) showToast(t('stopped'));
      state.stopRequested = false;
      renderAll();
    }
  }

  function hasValidBox(box) {
    if (!Array.isArray(box) || box.length !== 4) return false;
    let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
    for (const pt of box) {
      if (!Array.isArray(pt) || pt.length < 2) return false;
      const x = Number(pt[0]), y = Number(pt[1]);
      if (!Number.isFinite(x) || !Number.isFinite(y)) return false;
      if (x < minX) minX = x; if (x > maxX) maxX = x;
      if (y < minY) minY = y; if (y > maxY) maxY = y;
    }
    return maxX - minX > 1 && maxY - minY > 1;
  }

  function persistRegions() {
    writeStorage(STORAGE.ignoreRegions, JSON.stringify(state.ignoreRegions));
    updateSrvRegionsInfo();
  }

  function renderControls() {
    const active = getActiveItem();
    const hasItems = state.items.length > 0;
    const doneImgs = state.items.filter((it) => !it.isPdf && it.status === 'done');
    const doneCount = state.items.filter((it) => it.status === 'done').length;

    $('run-current-btn').disabled = !active || state.batchRunning;
    $('run-current-btn').textContent = active && active.status === 'done' ? t('rerunCurrentBtn') : t('runCurrentBtn');
    $('run-all-btn').disabled = !hasItems || state.batchRunning;
    $('stop-btn').hidden = !state.batchRunning;
    $('clear-btn').disabled = !hasItems;

    const activeHasText = active && active.status === 'done' && itemText(active).length > 0;
    $('send-translate-btn').disabled = !activeHasText;
    $('copy-all-btn').disabled = !activeHasText;
    $('export-txt-btn').disabled = !activeHasText;
    $('export-md-btn').disabled = !activeHasText;
    $('export-dual-pdf-btn').disabled = !(active && (active.isPdf || active.status === 'done')) && doneImgs.length === 0;
    $('export-all-txt-btn').hidden = doneCount < 2;
    $('export-all-md-btn').hidden = doneCount < 2;

    document.querySelectorAll('[data-layout]').forEach((btn) => {
      btn.classList.toggle('active', btn.getAttribute('data-layout') === state.layout);
    });
    document.querySelectorAll('[data-view]').forEach((btn) => {
      btn.classList.toggle('active', btn.getAttribute('data-view') === state.viewMode);
    });
    document.querySelectorAll('[data-tool]').forEach((btn) => {
      btn.classList.toggle('active', btn.getAttribute('data-tool') === state.tool);
    });
    $('formula-toggle').checked = state.formula;
    $('with-qr-toggle').checked = state.withQr;
  }

  function svgEl(tag, attrs = {}) {
    const el = document.createElementNS(SVG_NS, tag);
    for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
    return el;
  }

  function renderOverlays(item) {
    const svg = $('box-overlay');
    while (svg.firstChild) svg.removeChild(svg.firstChild);
    if (!item || item.isPdf || !item.naturalWidth || !item.naturalHeight) {
      svg.style.display = 'none';
      return;
    }

    const w = item.naturalWidth;
    const h = item.naturalHeight;
    svg.style.display = '';
    svg.setAttribute('viewBox', `0 0 ${w} ${h}`);
    svg.classList.toggle('mode-draw', state.tool === 'crop' || state.tool === 'ignore');

    // OCR boxes (shown in locate mode or when toggle checked in crop mode)
    if (state.showBoxes && item.status === 'done' && state.tool !== 'ignore') {
      item.lines.forEach((line, idx) => {
        if (!hasValidBox(line.box)) return;
        const pts = line.box.map((p) => `${Number(p[0]).toFixed(1)},${Number(p[1]).toFixed(1)}`).join(' ');
        const poly = svgEl('polygon', {
          points: pts,
          class: idx === state.selectedLineIdx ? 'ocr-box active' : 'ocr-box',
        });
        const title = svgEl('title');
        title.textContent = `#${idx + 1} ${line.text}`;
        poly.appendChild(title);
        if (state.tool === 'locate') {
          poly.addEventListener('click', (ev) => {
            ev.stopPropagation();
            selectLine(idx, true);
          });
        }
        svg.appendChild(poly);
      });
    }

    // Ignore regions (red dashed rectangles)
    state.ignoreRegions.forEach((r, idx) => {
      const x0 = Math.min(r[0], r[2]) * w;
      const y0 = Math.min(r[1], r[3]) * h;
      const rw = Math.abs(r[2] - r[0]) * w;
      const rh = Math.abs(r[3] - r[1]) * h;
      svg.appendChild(svgEl('rect', { x: x0, y: y0, width: rw, height: rh, class: 'ignore-rect' }));
      if (state.tool === 'ignore') {
        const btnSize = Math.max(16, Math.min(28, Math.max(w, h) * 0.025));
        const bx = Math.max(0, Math.min(w - btnSize, x0 + rw - btnSize));
        const by = Math.max(0, y0);
        const delBg = svgEl('rect', { x: bx, y: by, width: btnSize, height: btnSize, rx: 3, class: 'ignore-del-bg' });
        const delTxt = svgEl('text', {
          x: bx + btnSize / 2,
          y: by + btnSize * 0.72,
          'text-anchor': 'middle',
          'font-size': btnSize * 0.75,
          class: 'ignore-del-txt',
        });
        delTxt.textContent = '×';
        const onDel = (ev) => {
          ev.stopPropagation();
          ev.preventDefault();
          state.ignoreRegions.splice(idx, 1);
          persistRegions();
          renderPreview(getActiveItem());
        };
        delBg.addEventListener('pointerdown', onDel);
        delTxt.addEventListener('pointerdown', onDel);
        svg.appendChild(delBg);
        svg.appendChild(delTxt);
      }
    });

    // Active drag rectangle or finalized crop rectangle
    const rect = state.drawing || (state.tool === 'crop' ? state.cropRect : null);
    if (rect) {
      const x = Math.min(rect.x0, rect.x1);
      const y = Math.min(rect.y0, rect.y1);
      const rw = Math.abs(rect.x1 - rect.x0);
      const rh = Math.abs(rect.y1 - rect.y0);
      svg.appendChild(svgEl('rect', {
        x, y, width: rw, height: rh,
        class: state.tool === 'ignore' ? 'ignore-rect' : 'crop-rect',
      }));
    }
  }

  function renderPreview(item) {
    if (!item) {
      $('preview-card').hidden = true;
      $('preview-img').removeAttribute('src');
      return;
    }
    $('preview-card').hidden = false;
    $('meta-name').textContent = item.name;
    $('meta-name').title = item.name;
    $('meta-size').textContent = formatBytes(item.size);

    if (item.isPdf) {
      $('preview-tools').hidden = true;
      $('crop-action-bar').hidden = true;
      $('preview-stage').hidden = true;
      $('pdf-preview').hidden = false;
      $('pdf-name').textContent = item.name;
      $('pdf-sub').textContent = item.pages.length > 0
        ? `${formatBytes(item.size)} · ${item.pages.length} pages`
        : formatBytes(item.size);
      $('meta-dim').textContent = item.pages.length > 0 ? `${item.pages.length}p` : 'PDF';
      $('tool-hint').textContent = '';

      const badges = $('pdf-pages-badges');
      while (badges.firstChild) badges.removeChild(badges.firstChild);
      for (const p of item.pages) {
        const b = document.createElement('span');
        b.className = 'badge ' + (p.source === 'text' ? 'badge-success' : 'badge-accent');
        b.textContent = `P${p.page}: ${p.source === 'text' ? t('srcText') : t('srcOcr')} (${p.count})`;
        badges.appendChild(b);
      }
      return;
    }

    $('preview-tools').hidden = false;
    $('preview-stage').hidden = false;
    $('pdf-preview').hidden = true;
    $('show-boxes-wrap').hidden = state.tool === 'ignore';
    $('show-boxes-toggle').checked = state.showBoxes;

    const rCount = state.ignoreRegions.length;
    $('ignore-count-chip').hidden = rCount === 0;
    $('ignore-count-chip').textContent = t('regionsChip', { n: rCount });
    $('clear-regions-btn').hidden = rCount === 0;

    $('crop-action-bar').hidden = !(state.tool === 'crop' && state.cropRect);
    if (state.cropRect) {
      const cw = Math.round(Math.abs(state.cropRect.x1 - state.cropRect.x0));
      const ch = Math.round(Math.abs(state.cropRect.y1 - state.cropRect.y0));
      $('crop-info').textContent = `${cw}×${ch} px`;
    }

    const hints = { locate: t('hintLocate'), crop: t('hintCrop'), ignore: t('hintIgnore') };
    $('tool-hint').textContent = hints[state.tool] || '';

    if ($('preview-img').getAttribute('src') !== item.url) {
      $('preview-img').src = item.url;
      $('preview-img').alt = item.name;
    }
    $('meta-dim').textContent = item.naturalWidth && item.naturalHeight
      ? `${item.naturalWidth}×${item.naturalHeight}`
      : '—';
    renderOverlays(item);
  }

  function clientToNatural(ev, item) {
    const rect = $('preview-img').getBoundingClientRect();
    if (rect.width < 1 || rect.height < 1) return null;
    const x = Math.max(0, Math.min(item.naturalWidth, ((ev.clientX - rect.left) / rect.width) * item.naturalWidth));
    const y = Math.max(0, Math.min(item.naturalHeight, ((ev.clientY - rect.top) / rect.height) * item.naturalHeight));
    return { x, y };
  }

  async function cropRectToBlob(item, rect) {
    const x = Math.floor(Math.min(rect.x0, rect.x1));
    const y = Math.floor(Math.min(rect.y0, rect.y1));
    const w = Math.max(1, Math.round(Math.abs(rect.x1 - rect.x0)));
    const h = Math.max(1, Math.round(Math.abs(rect.y1 - rect.y0)));
    const canvas = document.createElement('canvas');
    canvas.width = w;
    canvas.height = h;
    const ctx = canvas.getContext('2d');
    ctx.drawImage($('preview-img'), x, y, w, h, 0, 0, w, h);
    return new Promise((resolve) => canvas.toBlob(resolve, 'image/png'));
  }

  function renderQueue() {
    if (state.items.length === 0) {
      $('queue-card').hidden = true;
      return;
    }
    $('queue-card').hidden = false;
    const total = state.items.length;
    const done = state.items.filter((it) => it.status === 'done' || it.status === 'error').length;
    $('queue-count').textContent = String(total);
    $('queue-summary').textContent = t('queueSummary', { done, total });
    $('batch-progress').style.width = `${total > 0 ? Math.round((done / total) * 100) : 0}%`;

    const list = $('queue-list');
    while (list.firstChild) list.removeChild(list.firstChild);

    for (const item of state.items) {
      const li = document.createElement('li');
      li.className = 'queue-item' + (item.id === state.activeId ? ' active' : '');

      if (item.isPdf) {
        const icon = document.createElement('div');
        icon.className = 'queue-thumb queue-thumb-pdf';
        icon.textContent = 'PDF';
        li.appendChild(icon);
      } else {
        const thumb = document.createElement('img');
        thumb.className = 'queue-thumb';
        thumb.src = item.url;
        thumb.alt = '';
        li.appendChild(thumb);
      }

      const info = document.createElement('div');
      info.className = 'queue-info';
      const name = document.createElement('div');
      name.className = 'queue-name';
      name.textContent = item.name;
      const sub = document.createElement('div');
      sub.className = 'queue-sub';
      const badge = document.createElement('span');
      if (item.status === 'pending') { badge.className = 'badge badge-neutral'; badge.textContent = t('statusPending'); }
      else if (item.status === 'running') { badge.className = 'badge badge-accent'; badge.textContent = t('statusRunning'); }
      else if (item.status === 'error') { badge.className = 'badge badge-danger'; badge.textContent = t('statusError'); }
      else { badge.className = 'badge badge-success'; badge.textContent = t('statusDone', { n: item.lines.length }); }
      sub.appendChild(badge);
      if (item.elapsedMs !== null) {
        const ms = document.createElement('span');
        ms.textContent = `${item.elapsedMs} ms`;
        sub.appendChild(ms);
      }
      info.appendChild(name);
      info.appendChild(sub);

      const rm = document.createElement('button');
      rm.type = 'button';
      rm.className = 'queue-remove';
      rm.title = t('removeTitle');
      rm.textContent = '×';
      rm.addEventListener('click', (ev) => { ev.stopPropagation(); removeItem(item.id); });

      li.appendChild(info);
      li.appendChild(rm);
      li.addEventListener('click', () => {
        state.activeId = item.id;
        state.selectedLineIdx = null;
        state.cropRect = null;
        renderAll();
      });
      list.appendChild(li);
    }
  }

  function autoResizeTextarea(ta) {
    ta.style.height = 'auto';
    ta.style.height = `${Math.max(28, ta.scrollHeight)}px`;
  }

  function selectLine(idx, scrollToRow) {
    state.selectedLineIdx = state.selectedLineIdx === idx ? null : idx;
    renderOverlays(getActiveItem());
    $('lines-view').querySelectorAll('.line-row').forEach((row) => {
      const active = Number(row.getAttribute('data-idx')) === state.selectedLineIdx;
      row.classList.toggle('active', active);
      if (active && scrollToRow) row.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
    });
  }

  function renderQrRow(text) {
    const row = document.createElement('div');
    row.className = 'qr-item-row';
    const txt = document.createElement('span');
    txt.className = 'qr-item-text';
    txt.textContent = text;
    row.appendChild(txt);
    const cp = document.createElement('button');
    cp.type = 'button';
    cp.className = 'btn btn-ghost btn-sm';
    cp.textContent = t('copyBtn');
    cp.addEventListener('click', () => copyText(text));
    row.appendChild(cp);
    if (isSafeHttpUrl(text)) {
      const a = document.createElement('a');
      a.href = text.trim();
      a.target = '_blank';
      a.rel = 'noopener noreferrer';
      a.className = 'btn btn-secondary btn-sm';
      a.textContent = t('openLink');
      row.appendChild(a);
    }
    return row;
  }

  function renderLineRow(item, line, idx, displayNum) {
    const row = document.createElement('div');
    row.className = 'line-row' + (idx === state.selectedLineIdx ? ' active' : '');
    row.setAttribute('data-idx', String(idx));

    const numBtn = document.createElement('button');
    numBtn.type = 'button';
    numBtn.className = 'line-index';
    numBtn.textContent = String(displayNum);
    numBtn.addEventListener('click', () => selectLine(idx, false));

    const input = document.createElement('textarea');
    input.className = 'line-input';
    input.rows = 1;
    input.value = line.text;
    input.addEventListener('input', () => {
      line.text = input.value;
      item.plainOverride = null;
      autoResizeTextarea(input);
    });
    input.addEventListener('focus', () => {
      if (!item.isPdf && state.selectedLineIdx !== idx) selectLine(idx, false);
    });

    const meta = document.createElement('div');
    meta.className = 'line-meta';
    const score = document.createElement('span');
    score.className = 'line-score';
    score.textContent = `${Math.round(line.score * 100)}%`;
    const copyBtn = document.createElement('button');
    copyBtn.type = 'button';
    copyBtn.className = 'line-copy';
    copyBtn.textContent = t('copyBtn');
    copyBtn.addEventListener('click', () => copyText(line.text));
    meta.appendChild(score);
    meta.appendChild(copyBtn);

    row.appendChild(numBtn);
    row.appendChild(input);
    row.appendChild(meta);
    return { row, input };
  }

  function renderResult(item) {
    if (!item) {
      $('stat-lines').textContent = t('statLines', { n: 0 });
      $('stat-ignored').hidden = true;
      $('stat-time').hidden = true;
      $('stat-bad-regex').hidden = true;
      $('bad-regex-box').hidden = true;
      $('qr-banner').hidden = true;
      $('error-banner').hidden = true;
      $('result-empty').hidden = false;
      $('result-loading').hidden = true;
      $('lines-view').hidden = true;
      $('plain-wrap').hidden = true;
      return;
    }

    $('stat-lines').textContent = t('statLines', { n: item.status === 'done' ? item.lines.length : 0 });
    $('stat-ignored').hidden = !(item.status === 'done' && item.ignored > 0);
    $('stat-ignored').textContent = t('statIgnored', { n: item.ignored || 0 });
    $('stat-time').hidden = item.elapsedMs === null;
    if (item.elapsedMs !== null) $('stat-time').textContent = `${item.elapsedMs} ms`;

    const badCount = (item.badRegex || []).length;
    $('stat-bad-regex').hidden = badCount === 0;
    $('stat-bad-regex').textContent = t('statBadRegex', { n: badCount });
    $('bad-regex-box').hidden = badCount === 0;
    if (badCount > 0) $('bad-regex-box').textContent = t('badRegexWarn', { list: item.badRegex.join(', ') });

    const qrList = $('qr-banner-list');
    while (qrList.firstChild) qrList.removeChild(qrList.firstChild);
    $('qr-banner').hidden = !(item.status === 'done' && item.qr.length > 0);
    if (item.qr.length > 0) {
      for (const q of item.qr) qrList.appendChild(renderQrRow(q));
    }

    $('error-banner').hidden = !(item.status === 'error' && item.error);
    if (item.error) $('error-banner').textContent = item.error;

    if (item.status === 'running') {
      $('result-empty').hidden = true;
      $('result-loading').hidden = false;
      $('lines-view').hidden = true;
      $('plain-wrap').hidden = true;
      return;
    }
    if (item.status !== 'done') {
      $('result-empty').hidden = false;
      $('result-loading').hidden = true;
      $('lines-view').hidden = true;
      $('plain-wrap').hidden = true;
      return;
    }

    $('result-loading').hidden = true;
    if (state.viewMode === 'plain') {
      $('result-empty').hidden = true;
      $('lines-view').hidden = true;
      $('plain-wrap').hidden = false;
      $('plain-view').value = itemText(item);
      $('plain-edited-note').hidden = item.plainOverride === null;
      return;
    }

    $('plain-wrap').hidden = true;
    const container = $('lines-view');
    while (container.firstChild) container.removeChild(container.firstChild);
    $('result-empty').hidden = true;
    container.hidden = false;

    if (item.lines.length === 0) {
      const msg = document.createElement('div');
      msg.className = 'empty-state';
      msg.textContent = t('noTextLines');
      container.appendChild(msg);
      return;
    }

    if (item.isPdf && item.pages.length > 0) {
      let runningIdx = 0;
      for (const p of item.pages) {
        const div = document.createElement('div');
        div.className = 'page-divider';
        const lbl = document.createElement('span');
        lbl.textContent = t('pageLabel', { n: p.page });
        const src = document.createElement('span');
        src.className = 'badge ' + (p.source === 'text' ? 'badge-success' : 'badge-accent');
        src.textContent = p.source === 'text' ? t('srcText') : t('srcOcr');
        div.appendChild(lbl);
        div.appendChild(src);
        container.appendChild(div);
        p.lines.forEach((line) => {
          const idx = runningIdx++;
          const { row, input } = renderLineRow(item, line, idx, idx + 1);
          container.appendChild(row);
          autoResizeTextarea(input);
        });
      }
      return;
    }

    item.lines.forEach((line, idx) => {
      const { row, input } = renderLineRow(item, line, idx, idx + 1);
      container.appendChild(row);
      autoResizeTextarea(input);
    });
  }

  function renderAll() {
    const active = getActiveItem();
    renderControls();
    renderPreview(active);
    renderQueue();
    renderResult(active);
  }

  function exportItems(items, format) {
    const done = items.filter((it) => it.status === 'done');
    if (done.length === 0) { showToast(t('noDoneExport'), 'error'); return; }
    const ext = format === 'md' ? 'md' : 'txt';
    const mime = format === 'md' ? 'text/markdown;charset=utf-8' : 'text/plain;charset=utf-8';
    if (done.length === 1) {
      const it = done[0];
      const txt = itemText(it);
      const body = format === 'md' ? `# ${it.name}\n\n${txt}\n` : `${txt}\n`;
      downloadBlob(new Blob([body], { type: mime }), `${safeStem(it.name)}.${ext}`);
      return;
    }
    const body = done.map((it) => {
      const txt = itemText(it);
      return format === 'md' ? `## ${it.name}\n\n${txt}` : `=== ${it.name} ===\n${txt}`;
    }).join('\n\n') + '\n';
    downloadBlob(new Blob([body], { type: mime }), `rumi-ocr-batch-${done.length}.${ext}`);
  }

  async function exportDualPdf() {
    const active = getActiveItem();
    let payload = null;
    let dlName = 'rumi.searchable.pdf';
    if (active && active.isPdf) {
      const pdfB64 = await readFileAsBase64(active.file);
      payload = {
        pdf_base64: pdfB64,
        ignore: parseIgnoreRules(),
        ignore_regions: state.ignoreRegions,
        filename: active.name,
      };
      dlName = `${safeStem(active.name)}.searchable.pdf`;
    } else {
      const targets = active && !active.isPdf && active.status === 'done'
        ? [active]
        : state.items.filter((it) => !it.isPdf && it.status === 'done');
      if (targets.length === 0) { showToast(t('dualPdfNeedDone'), 'error'); return; }
      const pages = [];
      for (const it of targets) {
        const b64 = await readFileAsBase64(it.file);
        pages.push({ base64: b64, lines: it.lines });
      }
      payload = { pages, ignore: parseIgnoreRules(), filename: targets[0].name };
      dlName = targets.length === 1 ? `${safeStem(targets[0].name)}.searchable.pdf` : `rumi-batch-${targets.length}.searchable.pdf`;
    }

    try {
      const resp = await apiFetch('/api/pdf/dual', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      });
      if (!resp.ok) {
        let msg = `HTTP ${resp.status}`;
        try { const e = await resp.json(); if (e.data) msg = e.data; } catch { /* ignore */ }
        showToast(msg, 'error');
        return;
      }
      const w = resp.headers.get('x-rumi-written') || '0';
      const s = resp.headers.get('x-rumi-skipped') || '0';
      const blob = await resp.blob();
      downloadBlob(blob, dlName);
      showToast(t('dualPdfDone', { w, s }), 'success');
    } catch (err) {
      showToast(t('networkError', { msg: err.message || String(err) }), 'error');
    }
  }

  // ── Tab 2: QR Code ────────────────────────────────────────────────────────
  async function scanQrFile(file) {
    if (!file || !isImageFile(file)) {
      showToast(t('unsupportedFile', { name: file ? file.name : 'file' }), 'error');
      return;
    }
    if (state.qrScanUrl) URL.revokeObjectURL(state.qrScanUrl);
    state.qrScanUrl = URL.createObjectURL(file);
    $('qr-scan-img').src = state.qrScanUrl;
    $('qr-scan-preview-wrap').hidden = false;
    $('qr-scan-error').hidden = true;
    const container = $('qr-scan-results');
    while (container.firstChild) container.removeChild(container.firstChild);

    try {
      const b64 = await readFileAsBase64(file);
      const resp = await apiFetch('/api/qr/scan', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ base64: b64 }),
      });
      if (resp.status === 401) { $('qr-scan-error').textContent = t('authFailed'); $('qr-scan-error').hidden = false; return; }
      const data = await resp.json();
      if (data.code !== 100) { $('qr-scan-error').textContent = data.data || 'Error'; $('qr-scan-error').hidden = false; return; }
      if (!data.data || data.data.length === 0) {
        const empty = document.createElement('div');
        empty.className = 'option-hint';
        empty.textContent = t('qrNoCode');
        container.appendChild(empty);
        return;
      }
      for (const text of data.data) {
        const card = document.createElement('div');
        card.className = 'qr-result-card';
        card.appendChild(renderQrRow(text));
        container.appendChild(card);
      }
    } catch (err) {
      $('qr-scan-error').textContent = t('networkError', { msg: err.message || String(err) });
      $('qr-scan-error').hidden = false;
    }
  }

  async function makeQr() {
    const text = $('qr-text-input').value.trim();
    const scale = Number($('qr-scale-input').value) || 8;
    $('qr-make-error').hidden = true;
    if (!text) {
      $('qr-make-error').textContent = t('qrEmptyText');
      $('qr-make-error').hidden = false;
      return;
    }
    try {
      const resp = await apiFetch('/api/qr/make', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ text, scale }),
      });
      if (!resp.ok) {
        let msg = `HTTP ${resp.status}`;
        try { const e = await resp.json(); if (e.data) msg = e.data; } catch { /* ignore */ }
        $('qr-make-error').textContent = msg;
        $('qr-make-error').hidden = false;
        return;
      }
      const blob = await resp.blob();
      if (state.qrMakeUrl) URL.revokeObjectURL(state.qrMakeUrl);
      state.qrMakeBlob = blob;
      state.qrMakeUrl = URL.createObjectURL(blob);
      $('qr-make-img').src = state.qrMakeUrl;
      $('qr-make-preview').hidden = false;
    } catch (err) {
      $('qr-make-error').textContent = t('networkError', { msg: err.message || String(err) });
      $('qr-make-error').hidden = false;
    }
  }

  // ── Tab 3: Plugins ────────────────────────────────────────────────────────
  async function loadPluginsList() {
    $('plugins-error').hidden = true;
    try {
      const resp = await apiFetch('/api/plugins', { cache: 'no-store' });
      if (resp.status === 401) { $('plugins-error').textContent = t('authFailed'); $('plugins-error').hidden = false; return; }
      const data = await resp.json();
      state.pluginList = Array.isArray(data.plugins) ? data.plugins : [];
      $('plugins-engine-badge').textContent = data.engine || 'native';
      $('plugins-pid-badge').hidden = !data.active_worker_pid;
      if (data.active_worker_pid) $('plugins-pid-badge').textContent = `PID ${data.active_worker_pid}`;
      const list = $('plugins-list');
      while (list.firstChild) list.removeChild(list.firstChild);
      if (state.pluginList.length === 0) {
        const hint = document.createElement('span');
        hint.className = 'option-hint';
        hint.textContent = t('pluginNoList');
        list.appendChild(hint);
        return;
      }
      for (const name of state.pluginList) {
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'btn btn-sm ' + (state.pluginLoaded === name ? 'btn-primary' : 'btn-secondary');
        btn.textContent = name;
        btn.addEventListener('click', () => loadPluginDetail(name));
        list.appendChild(btn);
      }
    } catch (err) {
      $('plugins-error').textContent = t('networkError', { msg: err.message || String(err) });
      $('plugins-error').hidden = false;
    }
  }

  function renderSchemaFields(container, fields, values) {
    while (container.firstChild) container.removeChild(container.firstChild);
    if (!fields || fields.length === 0) {
      const hint = document.createElement('span');
      hint.className = 'option-hint';
      hint.textContent = t('pluginNoFields');
      container.appendChild(hint);
      return;
    }
    for (const f of fields) {
      const row = document.createElement('div');
      row.className = 'schema-row';
      const lbl = document.createElement('label');
      lbl.className = 'schema-label';
      lbl.textContent = f.title || f.key;
      if (f.tool_tip) lbl.title = f.tool_tip;
      const curVal = Object.prototype.hasOwnProperty.call(values, f.key)
        ? values[f.key]
        : (f.kind && f.kind.default !== undefined ? String(f.kind.default) : '');

      let input;
      if (f.kind && f.kind.type === 'select' && Array.isArray(f.kind.options)) {
        input = document.createElement('select');
        input.className = 'input';
        for (const [val, text] of f.kind.options) {
          const opt = document.createElement('option');
          opt.value = val;
          opt.textContent = text || val;
          if (val === curVal) opt.selected = true;
          input.appendChild(opt);
        }
        input.addEventListener('change', () => { values[f.key] = input.value; });
      } else {
        input = document.createElement('input');
        input.type = 'text';
        input.className = 'input';
        input.placeholder = f.key;
        input.value = curVal;
        input.addEventListener('input', () => { values[f.key] = input.value; });
      }
      row.appendChild(lbl);
      row.appendChild(input);
      container.appendChild(row);
    }
  }

  async function loadPluginDetail(name) {
    $('plugins-error').hidden = true;
    $('plugins-status').textContent = `${name} …`;
    try {
      const resp = await apiFetch(`/api/plugins/${encodeURIComponent(name)}`, { cache: 'no-store' });
      const data = await resp.json();
      if (data.code !== 100) {
        $('plugins-error').textContent = data.data || 'Error';
        $('plugins-error').hidden = false;
        return;
      }
      state.pluginLoaded = data.name;
      state.pluginGlobalValues = { ...(data.global_values || {}) };
      state.pluginLocalValues = { ...(data.local_values || {}) };
      $('plugin-detail-card').hidden = false;
      $('plugin-detail-title').textContent = data.name;
      $('plugin-detail-group').textContent = data.group || 'ocr';
      $('plugins-status').textContent = t('pluginLoaded', { name: data.name, group: data.group || 'ocr' });
      renderSchemaFields($('plugin-global-fields'), data.global_fields, state.pluginGlobalValues);
      renderSchemaFields($('plugin-local-fields'), data.local_fields, state.pluginLocalValues);
      loadPluginsList();
    } catch (err) {
      $('plugins-error').textContent = t('networkError', { msg: err.message || String(err) });
      $('plugins-error').hidden = false;
    }
  }

  async function savePlugin(activate) {
    if (!state.pluginLoaded) return;
    $('plugins-error').hidden = true;
    try {
      const resp = await apiFetch(`/api/plugins/${encodeURIComponent(state.pluginLoaded)}`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          global: state.pluginGlobalValues,
          local: state.pluginLocalValues,
          activate,
        }),
      });
      const data = await resp.json();
      if (data.code !== 100) {
        $('plugins-error').textContent = data.data || 'Error';
        $('plugins-error').hidden = false;
        return;
      }
      showToast(t(activate ? 'pluginActivated' : 'pluginSaved', { name: state.pluginLoaded }), 'success');
      refreshStatus();
      loadPluginsList();
    } catch (err) {
      $('plugins-error').textContent = t('networkError', { msg: err.message || String(err) });
      $('plugins-error').hidden = false;
    }
  }

  async function switchNative() {
    $('plugins-error').hidden = true;
    try {
      const resp = await apiFetch('/api/plugins/native', { method: 'POST' });
      const data = await resp.json();
      if (data.code !== 100) {
        $('plugins-error').textContent = data.data || 'Error';
        $('plugins-error').hidden = false;
        return;
      }
      showToast(t('pluginSwitchedNative'), 'success');
      refreshStatus();
      loadPluginsList();
    } catch (err) {
      $('plugins-error').textContent = t('networkError', { msg: err.message || String(err) });
      $('plugins-error').hidden = false;
    }
  }

  // ── Tab 4: Settings & Logs ────────────────────────────────────────────────
  function updateSrvRegionsInfo() {
    $('srv-regions-info').textContent = t('srvRegionsInfo', {
      srv: state.srvRegions.length,
      loc: state.ignoreRegions.length,
    });
  }

  async function loadServerSettings() {
    $('srv-settings-error').hidden = true;
    $('srv-bad-regex').hidden = true;
    try {
      const resp = await apiFetch('/api/settings', { cache: 'no-store' });
      if (resp.status === 401) {
        $('srv-settings-error').textContent = t('authFailed');
        $('srv-settings-error').hidden = false;
        return;
      }
      const data = await resp.json();
      const s = data.settings || {};
      $('srv-layout').value = s.layout || 'by_line';
      $('srv-lang').value = s.lang || 'zh_CN';
      $('srv-theme').value = s.theme === 'dark' ? 'dark' : 'light';
      $('srv-formula').checked = Boolean(s.formula_mode);
      $('srv-ignore-rules').value = Array.isArray(s.ignore_rules) ? s.ignore_rules.join('\n') : '';
      state.srvRegions = Array.isArray(s.ignore_regions) ? s.ignore_regions : [];
      if (s.translate) {
        const tr = s.translate;
        $('srv-tr-engine').value = tr.engine || 'offline';
        $('srv-tr-deeplx').value = tr.deeplx_url || '';
        $('srv-tr-openai-base').value = tr.openai_base_url || '';
        $('srv-tr-openai-model').value = tr.openai_model || '';
        $('srv-tr-glossary').value = tr.glossary || '';
        $('srv-tr-deepl-key').value = '';
        $('srv-tr-openai-key').value = '';
        if ($('tr-engine').value === 'offline' && tr.engine) {
          $('tr-engine').value = tr.engine;
        }
      }
      state.tokenAuthRequired = Boolean(s.token_auth);
      updateAuthIndicators();
      updateSrvRegionsInfo();
    } catch (err) {
      $('srv-settings-error').textContent = t('networkError', { msg: err.message || String(err) });
      $('srv-settings-error').hidden = false;
    }
  }

  async function saveServerSettings(extraPatch = {}) {
    $('srv-settings-error').hidden = true;
    $('srv-bad-regex').hidden = true;
    const trPatch = {
      engine: $('srv-tr-engine').value,
      deeplx_url: $('srv-tr-deeplx').value.trim(),
      openai_base_url: $('srv-tr-openai-base').value.trim(),
      openai_model: $('srv-tr-openai-model').value.trim(),
      glossary: $('srv-tr-glossary').value,
    };
    if ($('srv-tr-deepl-key').value.trim()) trPatch.deepl_api_key = $('srv-tr-deepl-key').value.trim();
    if ($('srv-tr-openai-key').value.trim()) trPatch.openai_api_key = $('srv-tr-openai-key').value.trim();
    const patch = {
      layout: $('srv-layout').value,
      lang: $('srv-lang').value,
      theme: $('srv-theme').value,
      formula_mode: $('srv-formula').checked,
      ignore_rules: $('srv-ignore-rules').value.split(/\r?\n/).map((s) => s.trim()).filter(Boolean),
      translate: trPatch,
      ...extraPatch,
    };
    try {
      const resp = await apiFetch('/api/settings', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(patch),
      });
      const data = await resp.json();
      if (data.code !== 100) {
        $('srv-settings-error').textContent = data.data || 'Error';
        $('srv-settings-error').hidden = false;
        return;
      }
      if (data.settings && Array.isArray(data.settings.ignore_regions)) {
        state.srvRegions = data.settings.ignore_regions;
      }
      updateSrvRegionsInfo();
      if (Array.isArray(data.bad_regex) && data.bad_regex.length > 0) {
        $('srv-bad-regex').textContent = t('badRegexWarn', { list: data.bad_regex.join(', ') });
        $('srv-bad-regex').hidden = false;
      }
      showToast(t('srvSaved'), 'success');
      refreshStatus();
    } catch (err) {
      $('srv-settings-error').textContent = t('networkError', { msg: err.message || String(err) });
      $('srv-settings-error').hidden = false;
    }
  }

  async function loadLogs() {
    $('logs-error').hidden = true;
    try {
      const resp = await apiFetch('/api/logs?tail=65536', { cache: 'no-store' });
      if (resp.status === 401) {
        $('logs-error').textContent = t('authFailed');
        $('logs-error').hidden = false;
        return;
      }
      const data = await resp.json();
      $('logs-path').textContent = data.path || '';
      $('logs-view').textContent = data.text && data.text.length > 0 ? data.text : t('logsEmpty');
    } catch (err) {
      $('logs-error').textContent = t('networkError', { msg: err.message || String(err) });
      $('logs-error').hidden = false;
    }
  }

  async function downloadLogs() {
    try {
      const resp = await apiFetch('/api/logs?download=1', { cache: 'no-store' });
      if (!resp.ok) { showToast(resp.status === 401 ? t('authFailed') : `HTTP ${resp.status}`, 'error'); return; }
      downloadBlob(await resp.blob(), 'rumi.log');
    } catch (err) {
      showToast(t('networkError', { msg: err.message || String(err) }), 'error');
    }
  }

  // ── Tab 1.5: Translate ───────────────────────────────────────────────────
  async function runTranslate() {
    const text = $('tr-source').value;
    if (!text.trim()) return;
    $('tr-error').hidden = true;
    $('tr-run-btn').disabled = true;
    $('tr-run-btn').textContent = t('trRunningBtn');
    try {
      const resp = await apiFetch('/api/translate', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          text,
          from: $('tr-from').value,
          to: $('tr-to').value,
          engine: $('tr-engine').value,
          polish: $('tr-polish').checked,
        }),
      });
      const data = await resp.json();
      if (!resp.ok) {
        $('tr-error').textContent = data.error || `HTTP ${resp.status}`;
        $('tr-error').hidden = false;
        return;
      }
      $('tr-result').value = (data.texts || []).join('\n');
      $('tr-copy-btn').disabled = !$('tr-result').value;
      $('tr-elapsed').textContent = `${data.elapsed_ms || 0} ms`;
      $('tr-elapsed').hidden = false;
    } catch (err) {
      $('tr-error').textContent = t('networkError', { msg: err.message || String(err) });
      $('tr-error').hidden = false;
    } finally {
      $('tr-run-btn').disabled = false;
      $('tr-run-btn').textContent = t('trRunBtn');
    }
  }

  async function translateDocFile(file) {
    $('tr-doc-error').hidden = true;
    $('tr-doc-pick-btn').disabled = true;
    try {
      const b64 = await readFileAsBase64(file);
      const resp = await apiFetch('/api/translate/doc_upload', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          filename: file.name,
          base64: b64,
          from: $('tr-from').value,
          to: $('tr-to').value,
          engine: $('tr-engine').value,
          strategy: $('tr-doc-strategy').value,
          polish: $('tr-polish').checked,
        }),
      });
      if (!resp.ok) {
        const data = await resp.json().catch(() => ({}));
        $('tr-doc-error').textContent = data.error || `HTTP ${resp.status}`;
        $('tr-doc-error').hidden = false;
        return;
      }
      const blob = await resp.blob();
      const u = resp.headers.get('x-rumi-units') || '0';
      const ms = resp.headers.get('x-rumi-elapsed-ms') || '0';
      $('tr-doc-status').textContent = t('trDocDone', { u, ms });
      downloadBlob(blob, `${safeStem(file.name)}.bilingual.md`);
    } catch (err) {
      $('tr-doc-error').textContent = t('networkError', { msg: err.message || String(err) });
      $('tr-doc-error').hidden = false;
    } finally {
      $('tr-doc-pick-btn').disabled = false;
    }
  }

  async function loadTranslateModels() {
    $('tr-models-error').hidden = true;
    try {
      const resp = await apiFetch('/api/translate/models', { cache: 'no-store' });
      const data = await resp.json();
      if (!resp.ok) {
        $('tr-models-error').textContent = data.error || `HTTP ${resp.status}`;
        $('tr-models-error').hidden = false;
        return;
      }
      const wrap = $('tr-models-list');
      while (wrap.firstChild) wrap.removeChild(wrap.firstChild);
      for (const m of data.models || []) {
        const row = document.createElement('div');
        row.className = 'model-row';
        const meta = document.createElement('div');
        meta.className = 'model-meta';
        const k = document.createElement('span');
        k.className = 'model-key';
        k.textContent = m.key;
        const sz = document.createElement('span');
        sz.className = 'badge badge-ghost';
        sz.textContent = `${m.size_mb} MB`;
        meta.appendChild(k);
        meta.appendChild(sz);
        row.appendChild(meta);

        const acts = document.createElement('div');
        acts.className = 'inline-group';
        if (m.installed) {
          const b = document.createElement('span');
          b.className = 'badge badge-success';
          b.textContent = t('trModelInstalled');
          acts.appendChild(b);
          const rm = document.createElement('button');
          rm.type = 'button';
          rm.className = 'btn btn-danger btn-sm';
          rm.textContent = t('trModelRemove');
          rm.addEventListener('click', () => removeTranslateModel(m.key, rm));
          acts.appendChild(rm);
        } else {
          const inst = document.createElement('button');
          inst.type = 'button';
          inst.className = 'btn btn-secondary btn-sm';
          inst.textContent = t('trModelInstall');
          inst.addEventListener('click', () => installTranslateModel(m.key, inst));
          acts.appendChild(inst);
        }
        row.appendChild(acts);
        wrap.appendChild(row);
      }
    } catch (err) {
      $('tr-models-error').textContent = t('networkError', { msg: err.message || String(err) });
      $('tr-models-error').hidden = false;
    }
  }

  async function installTranslateModel(key, btn) {
    $('tr-models-error').hidden = true;
    btn.disabled = true;
    btn.textContent = t('trModelInstalling');
    try {
      const resp = await apiFetch('/api/translate/models/install', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ key }),
      });
      const data = await resp.json();
      if (!resp.ok) {
        $('tr-models-error').textContent = data.error || `HTTP ${resp.status}`;
        $('tr-models-error').hidden = false;
      }
      loadTranslateModels();
    } catch (err) {
      $('tr-models-error').textContent = t('networkError', { msg: err.message || String(err) });
      $('tr-models-error').hidden = false;
      btn.disabled = false;
      btn.textContent = t('trModelInstall');
    }
  }

  async function removeTranslateModel(key, btn) {
    $('tr-models-error').hidden = true;
    btn.disabled = true;
    try {
      const resp = await apiFetch('/api/translate/models/remove', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ key }),
      });
      const data = await resp.json();
      if (!resp.ok) {
        $('tr-models-error').textContent = data.error || `HTTP ${resp.status}`;
        $('tr-models-error').hidden = false;
      }
      loadTranslateModels();
    } catch (err) {
      $('tr-models-error').textContent = t('networkError', { msg: err.message || String(err) });
      $('tr-models-error').hidden = false;
      btn.disabled = false;
    }
  }

  // ── Event wiring ──────────────────────────────────────────────────────────
  document.querySelectorAll('.nav-tab').forEach((btn) => {
    btn.addEventListener('click', () => switchTab(btn.getAttribute('data-tab')));
  });
  $('status-btn').addEventListener('click', refreshStatus);
  $('token-btn').addEventListener('click', () => switchTab('settings'));
  $('auth-goto-btn').addEventListener('click', () => switchTab('settings'));
  $('lang-btn').addEventListener('click', () => {
    state.lang = state.lang === 'zh' ? 'en' : 'zh';
    writeStorage(STORAGE.lang, state.lang);
    applyI18n();
  });
  $('theme-btn').addEventListener('click', () => {
    const order = ['auto', 'light', 'dark'];
    state.theme = order[(order.indexOf(state.theme) + 1) % order.length];
    writeStorage(STORAGE.theme, state.theme);
    applyTheme();
  });

  document.querySelectorAll('[data-layout]').forEach((btn) => {
    btn.addEventListener('click', () => {
      state.layout = btn.getAttribute('data-layout');
      writeStorage(STORAGE.layout, state.layout);
      renderControls();
    });
  });
  $('formula-toggle').addEventListener('change', () => {
    state.formula = $('formula-toggle').checked;
    writeStorage(STORAGE.formula, state.formula ? '1' : '0');
  });
  $('with-qr-toggle').addEventListener('change', () => {
    state.withQr = $('with-qr-toggle').checked;
    writeStorage(STORAGE.withQr, state.withQr ? '1' : '0');
  });
  $('quick-ignore-btn').addEventListener('click', () => {
    $('quick-ignore-drawer').hidden = !$('quick-ignore-drawer').hidden;
  });
  $('stat-bad-regex').addEventListener('click', () => {
    $('quick-ignore-drawer').hidden = false;
    $('ignore-input').focus();
  });
  $('ignore-input').value = state.ignoreText;
  $('ignore-input').addEventListener('input', () => {
    state.ignoreText = $('ignore-input').value;
    writeStorage(STORAGE.ignore, state.ignoreText);
  });

  document.querySelectorAll('[data-tool]').forEach((btn) => {
    btn.addEventListener('click', () => {
      state.tool = btn.getAttribute('data-tool');
      state.drawing = null;
      if (state.tool !== 'crop') state.cropRect = null;
      renderPreview(getActiveItem());
      renderControls();
    });
  });

  $('clear-regions-btn').addEventListener('click', () => {
    state.ignoreRegions = [];
    persistRegions();
    renderPreview(getActiveItem());
  });

  // Preview SVG drag (crop / ignore region)
  const overlay = $('box-overlay');
  overlay.addEventListener('pointerdown', (ev) => {
    const active = getActiveItem();
    if (!active || active.isPdf || (state.tool !== 'crop' && state.tool !== 'ignore')) return;
    if (ev.button !== 0) return;
    const pt = clientToNatural(ev, active);
    if (!pt) return;
    ev.preventDefault();
    overlay.setPointerCapture(ev.pointerId);
    state.drawing = { x0: pt.x, y0: pt.y, x1: pt.x, y1: pt.y };
    if (state.tool === 'crop') state.cropRect = null;
    renderOverlays(active);
  });
  overlay.addEventListener('pointermove', (ev) => {
    if (!state.drawing) return;
    const active = getActiveItem();
    if (!active) return;
    const pt = clientToNatural(ev, active);
    if (!pt) return;
    state.drawing.x1 = pt.x;
    state.drawing.y1 = pt.y;
    renderOverlays(active);
  });
  overlay.addEventListener('pointerup', (ev) => {
    if (!state.drawing) return;
    const active = getActiveItem();
    const d = state.drawing;
    state.drawing = null;
    if (overlay.hasPointerCapture && overlay.hasPointerCapture(ev.pointerId)) {
      overlay.releasePointerCapture(ev.pointerId);
    }
    if (!active || Math.abs(d.x1 - d.x0) < 4 || Math.abs(d.y1 - d.y0) < 4) {
      renderOverlays(active);
      return;
    }
    if (state.tool === 'crop') {
      state.cropRect = d;
      renderPreview(active);
    } else if (state.tool === 'ignore') {
      if (state.ignoreRegions.length >= MAX_IGNORE_REGIONS) {
        showToast(t('regionsLimit'), 'error');
      } else {
        const w = active.naturalWidth || 1;
        const h = active.naturalHeight || 1;
        state.ignoreRegions.push([
          Math.min(d.x0, d.x1) / w,
          Math.min(d.y0, d.y1) / h,
          Math.max(d.x0, d.x1) / w,
          Math.max(d.y0, d.y1) / h,
        ]);
        persistRegions();
      }
      renderPreview(active);
    }
  });

  $('crop-cancel-btn').addEventListener('click', () => {
    state.cropRect = null;
    renderPreview(getActiveItem());
  });
  $('crop-dl-btn').addEventListener('click', async () => {
    const active = getActiveItem();
    if (!active || !state.cropRect) return;
    const blob = await cropRectToBlob(active, state.cropRect);
    if (blob) downloadBlob(blob, `${safeStem(active.name)}-crop.png`);
  });
  $('crop-copy-btn').addEventListener('click', async () => {
    const active = getActiveItem();
    if (!active || !state.cropRect) return;
    const blob = await cropRectToBlob(active, state.cropRect);
    if (!blob) return;
    if (window.isSecureContext && navigator.clipboard && window.ClipboardItem) {
      try {
        await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]);
        showToast(t('cropCopied'), 'success');
        return;
      } catch { /* fallback */ }
    }
    downloadBlob(blob, `${safeStem(active.name)}-crop.png`);
    showToast(t('cropCopyFallback'));
  });
  $('crop-ocr-btn').addEventListener('click', async () => {
    const active = getActiveItem();
    if (!active || !state.cropRect) return;
    const blob = await cropRectToBlob(active, state.cropRect);
    if (!blob) return;
    const file = new File([blob], `${safeStem(active.name)}-crop.png`, { type: 'image/png' });
    state.cropRect = null;
    state.tool = 'locate';
    addFiles([file]);
  });

  document.querySelectorAll('[data-view]').forEach((btn) => {
    btn.addEventListener('click', () => {
      state.viewMode = btn.getAttribute('data-view');
      renderControls();
      renderResult(getActiveItem());
    });
  });

  $('dropzone').addEventListener('click', (ev) => { if (!ev.target.closest('button')) $('file-input').click(); });
  $('dropzone').addEventListener('keydown', (ev) => { if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); $('file-input').click(); } });
  $('pick-btn').addEventListener('click', () => $('file-input').click());
  $('file-input').addEventListener('change', () => { if ($('file-input').files) { addFiles($('file-input').files); $('file-input').value = ''; } });
  $('run-current-btn').addEventListener('click', () => { const a = getActiveItem(); if (a) runQueueByIds([a.id]); });
  $('run-all-btn').addEventListener('click', () => {
    const pending = state.items.filter((it) => it.status !== 'done').map((it) => it.id);
    runQueueByIds(pending.length > 0 ? pending : state.items.map((it) => it.id));
  });
  $('stop-btn').addEventListener('click', () => { state.stopRequested = true; if (state.abortCtrl) state.abortCtrl.abort(); });
  $('clear-btn').addEventListener('click', clearAll);

  $('preview-img').addEventListener('load', () => {
    const active = getActiveItem();
    if (!active || active.isPdf) return;
    active.naturalWidth = $('preview-img').naturalWidth || 0;
    active.naturalHeight = $('preview-img').naturalHeight || 0;
    $('meta-dim').textContent = active.naturalWidth && active.naturalHeight
      ? `${active.naturalWidth}×${active.naturalHeight}` : '—';
    renderOverlays(active);
  });
  $('show-boxes-toggle').addEventListener('change', () => {
    state.showBoxes = $('show-boxes-toggle').checked;
    writeStorage(STORAGE.showBoxes, state.showBoxes ? '1' : '0');
    renderOverlays(getActiveItem());
  });

  $('send-translate-btn').addEventListener('click', () => {
    const txt = itemText(getActiveItem());
    if (!txt) return;
    $('tr-source').value = txt;
    switchTab('translate');
    runTranslate();
  });
  $('tr-swap-btn').addEventListener('click', () => {
    const f = $('tr-from').value;
    $('tr-from').value = $('tr-to').value;
    $('tr-to').value = f;
    const s = $('tr-source').value;
    $('tr-source').value = $('tr-result').value;
    $('tr-result').value = s;
    $('tr-copy-btn').disabled = !$('tr-result').value;
  });
  $('tr-run-btn').addEventListener('click', runTranslate);
  $('tr-copy-btn').addEventListener('click', () => copyText($('tr-result').value));
  $('tr-doc-pick-btn').addEventListener('click', () => $('tr-doc-input').click());
  $('tr-doc-input').addEventListener('change', () => {
    if ($('tr-doc-input').files && $('tr-doc-input').files[0]) {
      translateDocFile($('tr-doc-input').files[0]);
      $('tr-doc-input').value = '';
    }
  });
  $('tr-models-refresh-btn').addEventListener('click', loadTranslateModels);
  $('copy-all-btn').addEventListener('click', () => copyText(itemText(getActiveItem())));
  $('export-txt-btn').addEventListener('click', () => { const a = getActiveItem(); if (a) exportItems([a], 'txt'); });
  $('export-md-btn').addEventListener('click', () => { const a = getActiveItem(); if (a) exportItems([a], 'md'); });
  $('export-dual-pdf-btn').addEventListener('click', exportDualPdf);
  $('export-all-txt-btn').addEventListener('click', () => exportItems(state.items, 'txt'));
  $('export-all-md-btn').addEventListener('click', () => exportItems(state.items, 'md'));

  $('plain-view').addEventListener('input', () => {
    const a = getActiveItem();
    if (!a) return;
    a.plainOverride = $('plain-view').value;
    $('plain-edited-note').hidden = false;
  });
  $('plain-reset-btn').addEventListener('click', () => {
    const a = getActiveItem();
    if (!a) return;
    a.plainOverride = null;
    $('plain-view').value = itemText(a);
    $('plain-edited-note').hidden = true;
  });

  // QR events
  $('qr-scan-pick-btn').addEventListener('click', () => $('qr-file-input').click());
  $('qr-dropzone').addEventListener('click', () => $('qr-file-input').click());
  $('qr-file-input').addEventListener('change', () => {
    if ($('qr-file-input').files && $('qr-file-input').files[0]) {
      scanQrFile($('qr-file-input').files[0]);
      $('qr-file-input').value = '';
    }
  });
  $('qr-scale-input').addEventListener('input', () => { $('qr-scale-val').textContent = `${$('qr-scale-input').value} px`; });
  $('qr-make-btn').addEventListener('click', makeQr);
  $('qr-dl-btn').addEventListener('click', () => { if (state.qrMakeBlob) downloadBlob(state.qrMakeBlob, 'rumi-qr.png'); });

  // Plugins events
  $('plugins-refresh-btn').addEventListener('click', loadPluginsList);
  $('plugins-native-btn').addEventListener('click', switchNative);
  $('plugin-save-btn').addEventListener('click', () => savePlugin(false));
  $('plugin-activate-btn').addEventListener('click', () => savePlugin(true));

  // Settings & logs events
  $('srv-reload-btn').addEventListener('click', loadServerSettings);
  $('srv-save-btn').addEventListener('click', () => saveServerSettings());
  $('srv-sync-regions-btn').addEventListener('click', () => saveServerSettings({ ignore_regions: state.ignoreRegions }));
  $('srv-clear-regions-btn').addEventListener('click', () => saveServerSettings({ ignore_regions: [] }));
  $('token-input').value = state.token;
  $('token-vis-btn').addEventListener('click', () => {
    const show = $('token-input').type === 'password';
    $('token-input').type = show ? 'text' : 'password';
    $('token-vis-btn').textContent = show ? t('hideBtn') : t('showBtn');
  });
  $('token-save-btn').addEventListener('click', () => {
    state.token = $('token-input').value.trim();
    writeStorage(STORAGE.token, state.token);
    updateAuthIndicators();
    showToast(t('tokenSaved'), 'success');
  });
  $('token-clear-btn').addEventListener('click', () => {
    state.token = '';
    $('token-input').value = '';
    writeStorage(STORAGE.token, '');
    updateAuthIndicators();
    showToast(t('tokenCleared'));
  });
  $('logs-refresh-btn').addEventListener('click', loadLogs);
  $('logs-copy-btn').addEventListener('click', () => copyText($('logs-view').textContent || ''));
  $('logs-dl-btn').addEventListener('click', downloadLogs);

  // Global paste (routes to QR scan on QR tab, else OCR tab)
  document.addEventListener('paste', (ev) => {
    const cb = ev.clipboardData;
    if (!cb || !cb.items) return;
    const files = [];
    for (const item of cb.items) {
      if (item.kind === 'file' && item.type.startsWith('image/')) {
        const blob = item.getAsFile();
        if (blob) files.push(new File([blob], makePasteName(), { type: blob.type || 'image/png' }));
      }
    }
    if (files.length === 0) return;
    ev.preventDefault();
    if (state.tab === 'qr') scanQrFile(files[0]);
    else {
      if (state.tab !== 'ocr') switchTab('ocr');
      addFiles(files);
    }
  });

  // Full-window drag & drop
  const hasFiles = (ev) => ev.dataTransfer && Array.from(ev.dataTransfer.types || []).includes('Files');
  window.addEventListener('dragenter', (ev) => {
    if (!hasFiles(ev)) return;
    ev.preventDefault();
    state.dragDepth += 1;
    $('drag-overlay').hidden = false;
  });
  window.addEventListener('dragover', (ev) => { if (hasFiles(ev)) { ev.preventDefault(); ev.dataTransfer.dropEffect = 'copy'; } });
  window.addEventListener('dragleave', (ev) => {
    if (!hasFiles(ev)) return;
    state.dragDepth = Math.max(0, state.dragDepth - 1);
    if (state.dragDepth === 0) $('drag-overlay').hidden = true;
  });
  window.addEventListener('drop', (ev) => {
    if (!hasFiles(ev)) return;
    ev.preventDefault();
    state.dragDepth = 0;
    $('drag-overlay').hidden = true;
    const files = ev.dataTransfer.files;
    if (!files || files.length === 0) return;
    if (state.tab === 'qr') scanQrFile(files[0]);
    else {
      if (state.tab !== 'ocr') switchTab('ocr');
      addFiles(files);
    }
  });

  // Init
  applyI18n();
  refreshStatus();
  setInterval(refreshStatus, 15000);
})();
