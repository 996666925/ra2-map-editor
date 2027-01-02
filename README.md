# YR Map Editor

为 [VERA20k](https://github.com/YuriPlanet/vera20k) 制作的《红警 2：尤里的复仇》地图编辑器，使用 Rust、egui 和 wgpu 构建。

支持地形和对象编辑、任务制作、保存、试玩和导出。游戏资源需自行准备。

[快速开始](#快速开始) · [使用指南](docs/user-guide.md) · [连接 Agent](docs/agent-guide.md) · [命令行与批处理](docs/cli.md) · [从源码构建](#从源码构建) · [构建与发布](docs/releases.md)

## 可以做什么

| 方向 | 主要能力 |
| --- | --- |
| 地图创建 | 六种环境；随机地图支持地貌、资源、城镇、光照氛围、VERA 分享码和本地预设；2～120 个玩家起点 |
| 地形绘制 | 独立的框架显示与 2D 铺平、子块与完整模板、框选铺地、填充、高度、LAT 过渡、坡道、悬崖、高台、道路、水岸和桥梁 |
| 隧道编辑 | 绘制、查看、重绘和删除引擎 `[Tubes]` 路径；八方向路线支持撤销与重做 |
| 对象编辑 | 建筑、车辆、步兵、飞机、树木、污迹、覆盖物和起点；SHP/VXL 外观预览与拖动连刷 |
| 区域操作 | 按层选择、复制、剪切、粘贴、移动、删除、克隆，以及整笔撤销和重做 |
| 任务制作 | House、触发器、Tag/CellTag、变量、特遣部队、脚本、小队、基地节点和 AI 触发器；扩展系统（C# / TS） |
| 地图设置 | 名称、尺寸、可玩区域、光照、箱子规则和生产限制 |
| 保存与交付 | 后台保存、备份、自动恢复、内嵌预览、PNG 导出、独立 VERA20k 试玩、战役目录和任务包发布 |
| Mod 与自动化 | 地图创作、WASM 扩展，以及无需窗口或 GPU 的地图校验与图片导出 |
| Agent 连接 | 通过 MCP 连接运行中的编辑器，编辑区域、散布对象、布置矿区和铺地；支持图片预览、调整与撤销 |

六种环境为 `TEMPERATE`、`SNOW`、`URBAN`、`NEWURBAN`、`DESERT`、`LUNAR`；随机地图支持其中除月球外的五种。

## 快速开始

### 1. 下载并安装

在 [GitHub Releases](https://github.com/996666925/ra2-map-editor/releases) 下载对应系统的文件，无需安装 Rust。

| 系统 | 下载文件 |
| --- | --- |
| Windows x86_64 | `ra2-map-editor-windows-x86_64.zip` |
| Linux x86_64 | `ra2-map-editor-linux-x86_64.zip` |
| macOS Apple Silicon | `ra2-map-editor-macos-aarch64.dmg` |
| macOS Intel | `ra2-map-editor-macos-x86_64.dmg` |

Windows 和 Linux 解压 ZIP 后运行 `ra2-map-editor.exe` 或 `./ra2-map-editor`。macOS 打开 DMG，将 RA2 Map Editor 拖到「应用程序」后启动。

ZIP 和 macOS 应用都带有 MCP 程序，无需另行下载。连接说明见包内的 `AGENT.md`。

在“设置 → 检查更新”中安装更新时，编辑器和同目录的 MCP 会一起更新。安装后重启编辑器，并在客户端重新加载 MCP 服务。

首次启动时选择本机《尤里的复仇》或 Mod 的游戏资源目录。试玩还需要 `vera20k.exe`。

### 2. 编辑、保存和试玩

1. 在“文件 → 新建地图…”创建空白地图，或选择“新建随机地图…”。
2. 从顶部工具栏选择工具，在左侧调整参数、选择对象等素材，在中央画布下方选择地形地块，然后在画布中绘制；右侧提供地图导航、对象属性和图层控制。
3. 按 `Ctrl+S` 保存。每笔编辑可用 `Ctrl+Z` 撤销，表单中的有效输入会在保存前提交。
4. 点击“试玩”，选择遭遇战或单人任务并指定 `vera20k.exe`。试玩使用当前地图快照，包含尚未保存的修改。

地形工具、对象属性、任务制作、恢复与导出等详细说明见 [使用指南](docs/user-guide.md)。

### 3. 连接 Agent

点击右上角的 **Agent**，启用连接，将复制的 MCP 配置添加到客户端，再重新加载 MCP 服务。连接时保持编辑器运行。配置示例和常见问题见 [Agent 连接指南](docs/agent-guide.md)。

### 4. 构建扩展项目

在“扩展系统 → 新建项目…”中创建 **C#** 或 **TS (AssemblyScript)** 项目。C# 使用 .NET 模板，TS 使用 VERA20K SDK 提供的 `create-vera20k` 模板。编辑器不附带语言工具链。

C# 项目需要 **.NET SDK 10+** 和 .NET 10 运行时。缺少模板时会从 NuGet 自动安装（允许预发行版），已有模板可离线使用。

点击“构建”后，编辑器运行 `dotnet build Mod.slnx --configuration Release`，生成 `build/rules.wasm` 和 `build/ui.wasm`。首次构建需要联网还原依赖。

编辑器中的 TS 新建项目使用 `rules` 单模块模板。也可使用 Node.js 和 npm 创建 `rules`、`ui` 或 `bot` 模块：

```sh
npm create vera20k@latest my-rules -- --kind rules
cd my-rules
npm install
npm run check
npm run build
```

SDK 与模板说明见 [VERA20K TypeScript SDK](https://github.com/YuriPlanet/wasm-sdk/tree/main/typescript)，编辑器中的构建和嵌入步骤见[使用指南](docs/user-guide.md#任务制作)。

## 从源码构建

需要 Rust **1.100.1**、Git 和本机编译工具。Windows 需安装 **MSVC C++ 构建工具**；Rust 版本见 [rust-toolchain.toml](rust-toolchain.toml)。

克隆仓库并进入根目录后执行：

```powershell
cargo fetch --locked
cargo build --locked -p ra2-map-editor -p ra2-map-mcp
cargo run --locked
```

构建命令同时生成编辑器和 MCP。只执行 `cargo run --locked` 时，Cargo 不会构建 MCP。

引擎版本已固定，Cargo 会在首次构建时下载，无需初始化子模块。依赖缓存完整后可离线构建。

### 常用启动命令

```powershell
# 打开游戏 MIX 归档内的地图
cargo run --locked -- --game-dir 'D:/Games/YR' --map XMP03T4.MAP

# 打开磁盘地图
cargo run --locked -- --game-dir 'D:/Games/YR' --map 'D:/Maps/mission.map'

# 新建 80×80、8 个起点的温带地图
cargo run --locked -- --game-dir 'D:/Games/YR' --new-map 80x80 --players 8 --theater TEMPERATE

# 同时构建编辑器与 MCP 的 release 二进制
cargo build --locked --release -p ra2-map-editor -p ra2-map-mcp
```

编译结果在 `target/release/`，程序名为 `ra2-map-editor` 和 `ra2-map-mcp`，Windows 带 `.exe` 后缀。打包 ZIP 使用 `just release`，见 [构建与发布](docs/releases.md)。

也可通过 `RA2_DIR` 环境变量指定游戏目录，或用 `--profile` 加载 Mod 资源配置。更多参数和无窗口命令见 [命令行与批处理](docs/cli.md)。

## 常用操作

| 操作 | 快捷键或鼠标 |
| --- | --- |
| 绘制、放置、选择 | 左键；地形、资源和对象支持拖动连续绘制 |
| 画笔方向锁定 | 连刷时按住 `Shift`，沿一个地图轴向绘制，回拖可缩短；松开恢复自由绘制 |
| 平移地图 | 右键、中键或空格＋左键拖动。光标保持在按下位置，可连续平移，松开鼠标按键结束 |
| 缩放 | 鼠标滚轮，以鼠标位置为中心 |
| 适应地图 / 原始像素比例 | `Home` / `1` |
| 定位选中内容 | `F` |
| [通行图层 / 测路径](docs/user-guide.md#地图通行性与寻路分析) | `F8` / `F9`，依次点选起点和终点，再按 `F9` 保留路线并继续编辑 |
| 地形画笔 / 框选铺地 | `B` / `G` |
| 围合悬崖 / 矩形高台 | `C` / `H` |
| 隧道编辑工具 | `T` |
| 新建 / 保存 / 另存 | `Ctrl+N` / `Ctrl+S` / `Ctrl+Shift+S` |
| 撤销 / 重做 | `Ctrl+Z` / `Ctrl+Y` 或 `Ctrl+Shift+Z` |
| 复制 / 剪切 / 粘贴 | `Ctrl+C` / `Ctrl+X` / `Ctrl+V` |
| 克隆 / 删除 | `Ctrl+D` / `Delete` |
| 取消当前绘制或放置 | `Esc` 或单击右键 |
| 常用操作菜单 | 空闲时单击右键 |
| 帮助 | `F1` |

## 文档导航

| 想了解的内容 | 文档 |
| --- | --- |
| 新建地图、随机生成、地形与对象编辑 | [使用指南](docs/user-guide.md) |
| 连接 Agent、配置 MCP 和更新程序 | [Agent 连接指南](docs/agent-guide.md) |
| 地图设置、任务制作与表单输入 | [地图与任务设置](docs/user-guide.md#地图与任务设置) |
| 切换界面语言、维护翻译和添加语言 | [界面语言与翻译](crates/i18n/README.md) |
| 保存、备份、自动恢复和图片导出 | [保存与恢复](docs/user-guide.md#保存与恢复)、[预览与图片导出](docs/user-guide.md#预览与图片导出) |
| 试玩参数、分辨率和多显示器 | [在 VERA20k 中试玩](docs/user-guide.md#在-vera20k-中试玩) |
| 创建 AssemblyScript 模块并查阅 API | [VERA20K TypeScript SDK 与模板](https://github.com/YuriPlanet/wasm-sdk/tree/main/typescript) |
| 启动参数、Mod 配置和批量校验、导出、发布 | [命令行与批处理](docs/cli.md) |
| 打包和发布新版本 | [构建与发布](docs/releases.md) |
