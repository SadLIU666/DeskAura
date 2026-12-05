# DeskAura

基于 **Tauri v2 + Rust + Windows API** 的 Windows 桌面整理与交互增强工具：桌面层级挂载、原生图标提取、文件系统监听、原生桌面图标显隐控制、全局热键呼出、功能格子（剪贴板 / 待办 / 随记 / 天气）与液态玻璃质感。

## 下载（Windows x64）

- **NSIS 安装包**：[DeskAura_0.5.1_x64-setup.exe](https://github.com/SadLIU666/DeskAura/releases/download/v0.5.1/DeskAura_0.5.1_x64-setup.exe)
- **MSI 安装包**：[DeskAura_0.5.1_x64_en-US.msi](https://github.com/SadLIU666/DeskAura/releases/download/v0.5.1/DeskAura_0.5.1_x64_en-US.msi)
- 全部历史版本：[Releases](https://github.com/SadLIU666/DeskAura/releases)

## v0.5.1 更新内容

- **全新独立设置窗口**：仿 DeskBox 的侧边栏 + 卡片式布局（常规 / 外观 / 窗口与交互 / 文件与整理 / 功能格子 / 数据与备份 / 关于），支持设置搜索、深浅色自适应；点击托盘图标或工具条「⚙️ 设置」即可打开
- **性能重构，空闲零轮询**：全局热键改阻塞式消息循环、鼠标穿透改 WH_MOUSE_LL 低级钩子事件驱动、自动归类改文件系统 watcher 事件驱动（保留 10s 兜底扫描），待机 CPU 占用趋近 0
- **健壮性**：快捷键注册失败会在托盘 / 设置中提示；分辨率或显示器变化后桌面层自动重新适配；图标缓存锁拆分为短锁快照，扫描期间不再阻塞退出与清缓存
- **安全加固**：启用 CSP 内容安全策略；调试版（target\debug）禁止注册开机自启

## 主要功能

- **功能格子**：剪贴板历史（可搜索 / 置顶 / 一键回填）、待办清单、桌面随记（可一键导出为 md 文件）、实时天气；在「设置」中按需开关
- **液态玻璃质感**：三种预设（液态深灰 / 苹果高透折光 / 极简磨砂暗夜），鼠标跟随高光
- 隐藏 / 恢复 Windows 原生桌面图标，退出时自动恢复；看门狗子进程可在强杀 / 崩溃后兜底恢复
- 「新建文件 / 新建文件夹」按钮；隐藏原生图标时桌面新出现的文件自动归集到 `新建文件` 文件夹（等待写入完成再移动）
- 桌面空白处右键菜单：新建、打开归类文件夹、显隐盒子、整理、刷新
- 桌面层挂载、鼠标穿透与 `Alt + Space` 顶层呼出（Peek 模式）
- `Alt + F` 全局搜索、`Alt + H` 显示 / 隐藏整理盒子
- 桌面与指定文件夹扫描、带上限与过期清理的图标缓存、文件移动 / 重命名 / 回收站 / 提权运行
- 配置 JSON 导出 / 导入（含格子数据）、开机自启管理、托盘菜单

## 开发

```powershell
cd E:\AI\Gemini\DeskAura
cargo tauri dev      # 开发模式
cargo tauri build    # 生成 NSIS / MSI 安装包
```

前端为 `src/index.html` 静态页面。后端位于 `src-tauri/src/`，按职责拆分：

| 文件 | 职责 |
| :--- | :--- |
| `main.rs` | 入口、状态初始化、托盘、全局热键、设置窗口管理 |
| `models.rs` | AppState 与数据结构 |
| `commands.rs` | 全部 Tauri 命令 |
| `desktop.rs` | 桌面层级、原生图标显隐、状态回读与看门狗 |
| `icons.rs` | 原生图标提取与缓存读写 |
| `organizer.rs` | 文件系统 watcher 驱动的自动归类后台线程 |
| `mouse_hook.rs` | WH_MOUSE_LL 低级鼠标钩子（穿透与桌面空白右键检测） |
| `clipboard_watch.rs` | 系统剪贴板监听（含隐私格式过滤） |

## 自动发布

推送 `v*` 标签（如 `git tag v0.5.0 && git push origin v0.5.0`）会触发 `.github/workflows/release.yml`，自动构建 NSIS / MSI 并创建 Release 上传安装包。需要先在仓库 Settings → Actions → General 打开读写权限。

## 文档

完整的开发与使用说明见 [开发与使用说明.md](开发与使用说明.md)。
