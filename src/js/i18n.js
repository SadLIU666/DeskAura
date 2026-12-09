// DeskAura 设置页多语言（最小可行）
//
// 设计：以「中文原文」当 key。查不到译文就原样返回中文，
// 所以新增文案不需要先登记字典也不会露出 key，缺翻译只是没翻译而已。
// 覆盖范围：设置页静态文案 + 新增文案；桌面主窗口文案目前仍是中文，可按同一张表逐步迁移。

  declareModule('i18n', []);

  // 英文译文表（zh-CN 是原文，不需要表）
  const I18N_EN = {
    // 标题栏与搜索
    'DeskAura 设置': 'DeskAura Settings',
    '最小化': 'Minimize',
    '最大化/还原': 'Maximize / Restore',
    '关闭': 'Close',
    '搜索设置': 'Search settings',

    // 侧栏导航与页面标题
    '常规': 'General',
    '外观': 'Appearance',
    '窗口与交互': 'Window & Interaction',
    '快捷键': 'Hotkeys',
    '文件与整理': 'Files & Organize',
    '功能格子': 'Widgets',
    '数据与备份': 'Data & Backup',
    '关于': 'About',

    // 常规
    '开机自动启动': 'Start with Windows',
    '登录 Windows 后在后台启动 DeskAura': 'Launch DeskAura in the background after you sign in',
    '启动时自动折叠工具条': 'Collapse the toolbar on startup',
    '启动后工具条自动收起为小圆钮，保持桌面简洁': 'The toolbar folds into a small button after launch to keep the desktop clean',
    '新手引导': 'Quick start guide',
    '查看盒子创建、文件收纳、功能格子与快捷键说明': 'How to create boxes, store files, use widgets and hotkeys',
    '查看': 'View',
    '界面语言': 'Interface language',
    '切换设置页文案语言（桌面主窗口文案目前仍是中文）': 'Language of this settings page (the desktop layer is still Chinese-only)',
    '简体中文': 'Simplified Chinese',

    // 外观
    '应用主题': 'Theme',
    '选择 DeskAura 桌面层与盒子的玻璃质感主题': 'Glass style of the desktop layer and boxes',
    '液态玻璃': 'Liquid Glass',
    '水晶': 'Crystal',
    '曜石': 'Obsidian',
    '跟随系统': 'Follow system',
    '液态玻璃光学与边界物理': 'Liquid glass optics & edge physics',
    '壁纸自适应环境光与亮度对比度': 'Adapt to wallpaper color and brightness',
    '监听系统换壁纸事件实时提取主色，浅色壁纸自动加深衬底保障文字清晰': 'Reads the dominant wallpaper color on change; light wallpapers get a darker backdrop to keep text readable',
    '当前拾取的壁纸主色': 'Current wallpaper color',
    '重新取色': 'Re-pick',
    '盒子边界防重叠（物理贴边）': 'Keep boxes from overlapping',
    '移动或缩放盒子时禁止相互重合，保持 14px 清爽边界并支持贴边顺滑滑动': 'Boxes cannot overlap while moving or resizing, with a 14px gap and smooth edge snapping',
    '液态流光微循环': 'Liquid shimmer loop',
    '静止时在玻璃底层呈现极缓慢的虹彩流光律动': 'A very slow iridescent shimmer under the glass while idle',
    '呼吸隐身模式（极简桌面）': 'Breathing chrome (minimal desktop)',
    '鼠标移出盒子后自动隐藏控制按钮与滚动条，滑入时柔滑显现': 'Control buttons and scrollbars fade out when the pointer leaves a box',
    '功能格子隐私遮罩': 'Widget privacy mask',
    '共享屏幕或录屏时自动模糊剪贴板、待办与随记正文，悬停单条临时清晰': 'Blurs clipboard, todo and note text while sharing or recording; hover a row to reveal it',
    '全局界面呼吸密度': 'Interface density',
    '切换紧凑高效模式或宽松留白呼吸感': 'Switch between compact and roomy layouts',
    '紧凑（高密度）': 'Compact (dense)',
    '标准（平衡）': 'Standard (balanced)',
    '宽松（呼吸感）': 'Cozy (airy)',
    '特效等级': 'Effects level',

    // 功能格子
    '实时天气': 'Live weather',
    '根据网络位置自动定位，数据来自 open-meteo，离线时使用缓存': 'Located by network position, data from open-meteo, cached when offline',
    '＋ 添加格子': '+ Add widget',
    '删除': 'Remove',
    '未添加': 'Not added',
    '已添加': 'Added',
    '剪贴板监听': 'Clipboard watch',
    '随剪贴板格子自动启停；密码管理器标记的敏感内容自动跳过；历史最多保留 50 条': 'Follows the clipboard widget; skips items flagged as sensitive by password managers; keeps 50 entries',
    '清空历史': 'Clear history',
    '天气数据': 'Weather data',
    '清除本地缓存后，天气格子会在下次刷新时重新定位并拉取最新数据': 'After clearing the cache the weather widget re-locates and fetches fresh data',
    '清除缓存': 'Clear cache',
    '联网 IP 定位': 'Online IP location',
    '关闭后天气只用手动坐标或内置位置，不再向定位服务发送本机 IP；定位结果缓存 24 小时': 'When off, weather uses manual coordinates or the built-in location and never sends your IP to a location service; results are cached for 24 hours',
    '手动定位（自动定位失败时用）': 'Manual location (used when auto location fails)',
    '填写纬度和经度，例如深圳 22.52 / 113.38；留空则恢复自动定位': 'Enter latitude and longitude, e.g. Shenzhen 22.52 / 113.38; leave empty to restore auto location',
    '城市名（可选）': 'City (optional)',
    '纬度': 'Latitude',
    '经度': 'Longitude',
    '保存': 'Save',

    // 数据与备份
    '导出备份到桌面': 'Export backup to desktop',
    '将盒子布局、映射与全部格子数据导出为 DeskAura_Backup.json': 'Writes box layout, mappings and all widget data to DeskAura_Backup.json',
    '导出': 'Export',
    '导入恢复配置': 'Import and restore',

    // 布局与排列
    '布局与排列': 'Layout & Arrange',
    '一键整齐排列': 'Tidy up boxes',
    '将桌面上所有分类盒子重新排好（默认保留每个盒子原有尺寸）': 'Rearranges all boxes on the desktop (keeps each box size by default)',
    '排列': 'Arrange',
    '布局预设': 'Layout presets',
    '四种常用排法一键套用：网格 / 阶梯错位 / 单列堆叠 / 两侧留空。贴边收起的盒子保持原位': 'Four one-click layouts: grid / cascade / single column / both sides. Edge-docked boxes stay put',
    '网格': 'Grid',
    '阶梯': 'Cascade',
    '单列': 'Column',
    '两侧': 'Sides',
    '排列时保持盒子尺寸': 'Keep box sizes when arranging',
    '开启后「排列」与布局预设只挪动位置，不改变盒子原有宽高；关闭则按预设统一尺寸': 'When on, arranging and presets only move boxes and never resize them; when off, presets unify sizes',
    '网格吸附': 'Snap to grid',
    '拖动或缩放盒子松手时，位置与尺寸对齐到 8px 网格，手摆也能整齐': 'Snaps position and size to an 8px grid when you release a box, so hand-placed boxes line up',
    '撤销上次布局调整': 'Undo last layout change',
    '分辨率变化时的自动迁移、布局预设都会先存快照，这里可以一键退回调整前': 'Auto migration on resolution change and layout presets save a snapshot first, so you can roll back here',
    '撤销': 'Undo',

    // 提示语
    '天气缓存已清除，正在重新获取': 'Weather cache cleared, fetching again',
    '已恢复自动定位': 'Auto location restored',
    '经纬度必须是数字': 'Latitude and longitude must be numbers',
    '已保存，天气格子正在重新获取': 'Saved, the weather widget is refreshing',
    '已更新定位设置，天气格子正在重新获取': 'Location setting updated, the weather widget is refreshing'
  };

  function getLang() {
    const saved = localStorage.getItem('deskaura_lang');
    return saved === 'en' ? 'en' : 'zh-CN';
  }

  function setLang(lang) {
    localStorage.setItem('deskaura_lang', lang === 'en' ? 'en' : 'zh-CN');
  }

  // 翻译一段中文原文；没有登记译文就原样返回
  function t(zh) {
    if (getLang() !== 'en') return zh;
    return I18N_EN[zh] || zh;
  }

  // 把整棵 DOM 里的静态文案换成当前语言。
  // 只在英文下才会改写；中文是原文，直接跳过，避免无谓的 DOM 写入。
  function applyI18n(root) {
    if (getLang() !== 'en') return;
    const scope = root || document.body;
    if (!scope) return;
    const walker = document.createTreeWalker(scope, NodeFilter.SHOW_TEXT);
    const nodes = [];
    while (walker.nextNode()) nodes.push(walker.currentNode);
    nodes.forEach((node) => {
      const parent = node.parentElement;
      if (parent && (parent.tagName === 'SCRIPT' || parent.tagName === 'STYLE')) return;
      const raw = node.nodeValue;
      const trimmed = raw.trim();
      if (!trimmed) return;
      const en = I18N_EN[trimmed];
      if (en) node.nodeValue = raw.replace(trimmed, en);
    });
    scope.querySelectorAll('[placeholder],[title]').forEach((el) => {
      if (el.placeholder && I18N_EN[el.placeholder]) el.placeholder = I18N_EN[el.placeholder];
      if (el.title && I18N_EN[el.title]) el.title = I18N_EN[el.title];
    });
  }
