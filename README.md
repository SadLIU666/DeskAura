# DeskAura

基于 **Tauri v2 + Rust + Windows API** 的 Windows 桌面整理与交互增强工具：桌面层级挂载、原生图标提取、文件系统监听、原生桌面图标显隐控制，以及全局热键呼出。

## 下载（Windows x64）

- **NSIS 安装包**：[DeskAura_0.4.0_x64-setup.exe](https://github.com/SadLIU666/DeskAura/releases/download/v0.4.0/DeskAura_0.4.0_x64-setup.exe)
- **MSI 安装包**：[DeskAura_0.4.0_x64_en-US.msi](https://github.com/SadLIU666/DeskAura/releases/download/v0.4.0/DeskAura_0.4.0_x64_en-US.msi)
- 全部历史版本：[Releases](https://github.com/SadLIU666/DeskAura/releases)

## 主要功能

- 隐藏 / 恢复 Windows 原生桌面图标，退出时自动恢复
- 「新建文件 / 新建文件夹」按钮；隐藏原生图标时桌面新出现的文件自动归集到 `新建文件` 文件夹
- 桌面层挂载、鼠标穿透与 `Alt + Space` 顶层呼出（Peek 模式）
- `Alt + F` 全局搜索、`Alt + H` 显示 / 隐藏整理盒子
- 桌面与指定文件夹扫描、图标缓存、文件移动 / 重命名 / 回收站 / 提权运行
- 配置 JSON 导出 / 导入、开机自启管理、托盘菜单

## 开发

```powershell
cd E:\AI\Gemini\DeskAura
cargo tauri dev      # 开发模式
cargo tauri build    # 生成 NSIS / MSI 安装包
```

前端为 `src/index.html` 静态页面，后端为 `src-tauri/src/main.rs`。

## 文档

完整的开发与使用说明见 [开发与使用说明.md](开发与使用说明.md)。
