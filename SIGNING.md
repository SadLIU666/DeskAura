# 代码签名指引（消除 SmartScreen 拦截）

当前发布的安装包**未做商业代码签名**，因此用户在首次运行时会看到 Windows SmartScreen
「已保护你的电脑」蓝框提示（点击「更多信息 → 仍要运行」即可继续）。这属于签名缺失的正常表现，
不代表程序有问题（源码完全公开）。

下面是两种可选的正规签名方案，任选其一即可让安装包与主程序带上受信任签名。

## 方案 A：Azure Trusted Signing（推荐，成本最低）

Microsoft 官方的托管签名服务，个人开发者可申请，约 **$9.99/月** 起。

1. 在 Azure 门户创建 `Trusted Signing Account`，完成个人/企业身份验证（Individual 或 Organization）。
2. 创建一个 `Certificate Profile`，类型选 `Public Trust`。
3. 安装签名工具并登录：

   ```powershell
   dotnet tool install --global AzureSignTool
   az login
   ```

4. 对 Tauri 产物签名（在 `cargo tauri build` 之后执行）：

   ```powershell
   AzureSignTool sign -kvu "https://<region>.codesigning.azure.net" `
     -kvi "<account-name>" -kvt "<tenant-id>" -kvc "<cert-profile-name>" `
     -kvs "<client-secret>" -tr http://timestamp.digicert.com -td sha256 `
     "src-tauri\target\release\bundle\nsis\DeskAura_0.6.0_x64-setup.exe"
   ```

5. 在 `.github/workflows/release.yml` 中把上述步骤加在打包之后、上传 artifact 之前，
   凭据通过 GitHub Secrets 注入（`AZURE_CLIENT_ID` / `AZURE_CLIENT_SECRET` / `AZURE_TENANT_ID`）。

## 方案 B：传统 OV/EV 代码签名证书

从 DigiCert / Sectigo / SSL.com 等 CA 购买 OV 证书（约 $200–400/年，EV 更贵但立即获得
SmartScreen 信誉）。拿到 `.pfx` 后：

```powershell
signtool sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 `
  /f cert.pfx /p <password> `
  "src-tauri\target\release\bundle\nsis\DeskAura_0.6.0_x64-setup.exe"
```

同时给主程序 `deskaura.exe` 签名，保证运行期也不会被拦截。

## 与自动更新的关系

自动更新（`tauri-plugin-updater`）使用 **minisign 密钥**（与本仓库 `.tauri/deskaura.key`
对应），与上面提到的 **Windows 代码签名证书是两套独立机制**：

- 更新包的完整性与来源由 `pubkey`（在 `tauri.conf.json` 的 `plugins.updater.pubkey`）校验；
- SmartScreen 拦截与否取决于 Windows 代码签名证书。

两者都需要时，先做 SmartScreen 签名，再做 updater 签名（`cargo tauri build` 会自动用
`TAURI_SIGNING_PRIVATE_KEY` 生成 `.sig`）。

## 重要提醒

- `.tauri/deskaura.key`（私钥）**已加入 .gitignore，切勿提交或外泄**；一旦丢失，已发布版本将无法接收后续更新。
- CI 自动发布**已配置好**：仓库 Secrets 已存入 `TAURI_SIGNING_PRIVATE_KEY`（私钥内容）与
  `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`（空密码），`.github/workflows/release.yml` 已接入。
  推送 `v*` 标签即可自动构建带签名的安装包并发布 Release。
- 私钥在 `C:\Users\Administrator\.tauri\deskaura.key` 另有一份本地备份；请再自行复制一份到
  离线介质（U 盘 / 云盘），两处都丢失则已发布版本将永远无法接收更新。
