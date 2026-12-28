# 构建与发布

[返回 README](../README.md) · [从源码构建](../README.md#从源码构建) · [Agent 连接指南](agent-guide.md)

## 本地打包

准备好 [编译环境](../README.md#从源码构建) 和 `just`，在仓库根目录执行：

```powershell
just release
```

命令会用 `dist` profile 同时编译编辑器和 MCP，在 `dist/` 下生成两个独立程序和一个 ZIP。Windows 稳定版还会生成 `manifest.json`。macOS 本地 ZIP 装有两个独立程序；CI 会将它们封装成应用，再生成应用 ZIP 和 DMG。

可指定标签和 Rust target：

```powershell
just release v0.5.3 x86_64-pc-windows-msvc
just release dev-abcdef0
```

标签默认取 Cargo 版本，target 默认取 `CARGO_BUILD_TARGET`，未设置时用本机目标。指定其他 target 需要自行准备链接环境。

稳定标签必须是与 `Cargo.toml` 一致的 `vX.Y.Z`，不接受预发行号或构建元数据；开发标签用 `dev-` 加 7 位十六进制提交短码。

`cargo build --release` 只编译程序，不打包。

## 发布文件

[Release workflow](../.github/workflows/release.yml) 构建四个平台：

| 平台 | Rust target | 完整发布包 | 独立 MCP 附件 |
| --- | --- | --- | --- |
| Windows x86_64 | `x86_64-pc-windows-msvc` | `ra2-map-editor-windows-x86_64.zip` | `ra2-map-mcp-windows-x86_64.exe` |
| Linux x86_64 | `x86_64-unknown-linux-gnu` | `ra2-map-editor-linux-x86_64.zip` | `ra2-map-mcp-linux-x86_64` |
| macOS Apple Silicon | `aarch64-apple-darwin` | `ra2-map-editor-macos-aarch64.dmg` | `ra2-map-mcp-macos-aarch64` |
| macOS Intel | `x86_64-apple-darwin` | `ra2-map-editor-macos-x86_64.dmg` | `ra2-map-mcp-macos-x86_64` |

Windows/Linux 另有独立编辑器下载：`ra2-map-editor-windows-x86_64.exe` 和 `ra2-map-editor-linux-x86_64`。macOS 另有同名 ZIP，装有已签名的完整应用包，供自动更新使用。

版本号放在 Release 标签里，稳定版文件名不带版本。预览版在平台前加 `dev-`，如 `ra2-map-mcp-dev-linux-x86_64`，也不生成更新清单。

### 包内文件

Windows/Linux ZIP 中包含：

```text
ra2-map-editor.exe    # Linux 为 ra2-map-editor
ra2-map-mcp.exe       # Linux 为 ra2-map-mcp
README.md
AGENT.md
```

macOS DMG 中有 `RA2 Map Editor.app`、「应用程序」快捷方式和两份说明。编辑器与 MCP 都在应用的 `Contents/MacOS/` 下。

`AGENT.md` 复制自 `docs/agent-guide.md`。包内不含游戏资源、Node.js 或 .NET SDK。

## GitHub Actions 发布

### 稳定版

1. 修改根目录 `Cargo.toml` 的 workspace 版本，更新 `Cargo.lock`。
2. 在 [CHANGELOG.md](../CHANGELOG.md) 顶部添加与标签一致的标题，如 `## v0.5.8`，下面用短句分条写出改动。
3. 运行 `just release-notes` 预览正文。对应标题缺失、重复或内容为空时，发布会报错。
4. 提交版本号和更新日志。检查通过后，推送对应的 `vX.Y.Z` 标签，或在 Actions 中选择该标签运行 Release。

### 预览版

在 Actions 中手动选择分支运行 Release，版本名为 `dev-<提交短码>`。GitHub 自动生成变更记录，无需填写更新日志。

### 上传附件

四个平台都构建成功后，CI 才会上传到 GitHub Release。Windows/Linux 上传 ZIP、独立编辑器和 MCP，macOS 上传 DMG、应用 ZIP 和独立 MCP。macOS 应用使用 ad hoc 签名，尚未接入 Developer ID 签名和公证。

## 自动更新

更新器只安装稳定版的完整 ZIP，先校验 SHA-256，再检查包中的编辑器和 MCP。Windows/Linux 将两个程序一起替换，原来没有 MCP 时会补上；macOS 替换整个已签名的应用包。替换失败会尝试恢复旧文件，无法恢复的备份会保留并在错误信息中给出路径。Windows 上仍在运行的旧程序备份会在进程退出后，于下次启动时清理。

安装后需要重启编辑器，并在 MCP 客户端重新加载服务。配置到其他目录的独立 MCP 需要手动更新。

Windows 的 `manifest.json` 同时记录 ZIP 和编辑器 EXE 的摘要。ZIP 供新更新器使用，EXE 条目供旧版更新器过渡。同步到下载服务器时，请同时上传 ZIP、EXE 和清单，最后替换清单，避免客户端下载到未上传完整的更新包。

## 检查

修改打包代码后运行：

```powershell
cargo test --locked -p ra2-map-release
cargo fmt -p ra2-map-release -- --check
cargo clippy --locked -p ra2-map-release --no-deps --all-targets -- -D warnings
```

测试会检查文件命名、MCP 和 ZIP 内容、Windows 更新清单，以及缺失程序时的处理。Unix 上还检查执行权限，不需要游戏资源。

workflow 用 `actionlint .github/workflows/release.yml` 检查。DMG 和签名需要在 macOS 上验证，发布前还应跑一次 workflow 确认附件齐全。
