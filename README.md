# DeskAura

基于 **Tauri v2 + Rust + Windows API** 的 Windows 桌面整理与交互增强工具：桌面层级挂载、原生图标提取、文件系统监听、原生桌面图标显隐控制、全局热键呼出、功能格子（剪贴板 / 待办 / 随记 / 天气）与液态玻璃质感。

## 下载（Windows x64）

- **NSIS 安装包**：[DeskAura_0.6.0_x64-setup.exe](https://github.com/SadLIU666/DeskAura/releases/download/v0.6.0/DeskAura_0.6.0_x64-setup.exe)
- **MSI 安装包**：[DeskAura_0.6.0_x64_en-US.msi](https://github.com/SadLIU666/DeskAura/releases/download/v0.6.0/DeskAura_0.6.0_x64_en-US.msi)
- 全部历史版本：[Releases](https://github.com/SadLIU666/DeskAura/releases)

## v0.6.0 更新内容

- **拖拽入盒**：从资源管理器 / 浏览器直接把文件拖进盒子即可收纳；映射了「传送门」文件夹的盒子会执行真实移动
- **布局清晰不再跑丢**：盒子坐标按视口比例存储，改分辨率 / 切换缩放比 / 接副屏后自动按比例迁移并兜底拉回可视区
- **主题跟随系统**：外观新增「跟随系统」档，深浅色切换自动换玻璃质感
- **应用内自动更新**：设置 → 关于 → 检查更新，走 GitHub Releases + minisign 签名校验，下载完成后自动重启（见 [SIGNING.md](SIGNING.md)）
- **拼音首字母搜索**：`Alt+F` 全局搜索支持首字母，`jsq` → 计算器、`wx` → 微信
- **待办到点提醒**：待办项可设置提醒时间，到点弹 Windows 系统通知
- **性能细节**：图标缓存落盘免去全量克隆；桌面扫描增量签名，无变化时不再重复传输图标数据
- **winget 上架材料**：`dist/winget/` 内含 manifest，可提交至 winget-pkgs（见 [dist/winget/README.md](dist/winget/README.md)）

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
