# winget 上架材料（DeskAura）

本目录是提交到 [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) 的 manifest。
上架后用户可直接：

```powershell
winget install SadLIU666.DeskAura
```

## 文件说明

| 文件 | 作用 |
| :--- | :--- |
| `SadLIU666.DeskAura.yaml` | 版本声明 |
| `SadLIU666.DeskAura.installer.yaml` | 安装器（NSIS，用户级安装，静默 `/S`） |
| `SadLIU666.DeskAura.locale.zh-CN.yaml` | 中文语言包与描述 |

## 提交步骤（每个新版本一次）

1. 安装 wingetcreate：

   ```powershell
   winget install Microsoft.WingetCreate
   ```

2. 直接在本地生成并提交 PR（需 GitHub 授权）：

   ```powershell
   wingetcreate update SadLIU666.DeskAura `
     --version 0.7.32 `
     --urls https://github.com/SadLIU666/DeskAura/releases/download/v0.7.32/DeskAura_0.7.32_x64-setup.exe `
     --submit
   ```

   或手动 fork `microsoft/winget-pkgs`，把本目录三个 yaml 放到
   `manifests/s/SadLIU666/DeskAura/0.7.32/` 下后提交 PR。

3. 等待 `winget-pkgs` 的自动校验（installer 可下载、SHA256 匹配、manifest schema 通过）。

## 注意

- 版本号、`InstallerUrl`、`InstallerSha256` 每个版本都要更新（SHA256 可用
  `Get-FileHash .\DeskAura_0.7.32_x64-setup.exe -Algorithm SHA256` 得到）。
- 若后续接入代码签名（见 `SIGNING.md`），可在 installer yaml 中追加
  `SignatureSha256` 字段提升可信度。
- 安装包为 **用户级安装（currentUser）**，无需管理员权限，符合 winget 的 `Scope: user` 声明。
