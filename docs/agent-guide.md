# Agent 使用指南

在支持 MCP 的客户端里，可以让 Agent 查询、编辑和保存地图。连接由 `ra2-map-mcp` 转接，地图仍在编辑器中打开，改动可以在画布上查看和撤销。

## 连接

1. Windows/Linux 解压下载的 ZIP；macOS 将 DMG 中的应用拖到「应用程序」。这两种包都已包含 MCP。
2. 启动编辑器，打开或新建地图，点击右上角的 **Agent** 并启用连接。
3. 点击“复制 MCP 配置”，将配置加入客户端设置，再重新加载 MCP 服务。

例如，Windows 下安装在 `H:/Tools/MapEditor/` 时：

```json
{
  "mcpServers": {
    "ra2-map-editor": {
      "command": "H:/Tools/MapEditor/ra2-map-mcp.exe",
      "args": ["--client-id", "my-agent"]
    }
  }
}
```

`command` 填 MCP 程序的绝对路径，参数放在 `args` 中。Windows 路径可用 `/` 或 `\\`；路径有空格时，保留在 JSON 字符串里即可。多个客户端各用一个固定的 `client-id`。

Linux 和 macOS 的路径示例：

| 系统 | `command` |
| --- | --- |
| Linux | `/home/alice/Tools/MapEditor/ra2-map-mcp` |
| macOS | `/Applications/RA2 Map Editor.app/Contents/MacOS/ra2-map-mcp` |

客户端会自行启动 MCP 程序，使用时保持编辑器运行。连接后调用 `get_editor_state`，检查是否连到了预期的地图。

### 打开了多个编辑器时

先用 `get_editor_state` 列出实例：

```json
{"list_sessions": true}
```

再调用一次，填入要连接的 `instance_id`：

```json
{"instance_id": "返回的目标实例 ID"}
```

## 单独安装 MCP

如果只需要补装 MCP，从编辑器所在的 Release 下载对应附件：

| 系统 | 文件名 |
| --- | --- |
| Windows x86_64 | `ra2-map-mcp-windows-x86_64.exe` |
| Linux x86_64 | `ra2-map-mcp-linux-x86_64` |
| macOS Apple Silicon | `ra2-map-mcp-macos-aarch64` |
| macOS Intel | `ra2-map-mcp-macos-x86_64` |

把客户端的 `command` 改成下载文件的绝对路径。Linux/macOS 还需加上执行权限，例如：

```sh
chmod +x ./ra2-map-mcp-linux-x86_64
```

把下载的 MCP 放到编辑器旁，无需改名。编辑器会优先查找同目录下的 `ra2-map-mcp`（Windows 带 `.exe`），也能识别当前系统和 CPU 架构对应的独立发布文件名，包括带 `dev-` 的预览版；正式版和预览版同时存在时，优先选择与编辑器文件名对应的版本。复制出的配置会指向实际找到的文件。macOS 直接安装 DMG 更方便。

## 更新

在“设置 → 检查更新”中安装更新，会同时更新编辑器和同目录的 MCP；缺少 MCP 时会一并补上。macOS 会替换整个应用包。安装后保存地图、重启编辑器，再在客户端重新加载 MCP 服务。

手动更新时，先关闭编辑器并停止 MCP 服务，再安装同一个 Release 的两个程序。Windows/Linux 替换解压目录中的程序，macOS 替换整个应用。MCP 如果放在其他目录，需要自行更新；安装位置变了就重新复制配置。

## 常见问题

| 现象或错误 | 处理方法 |
| --- | --- |
| 编辑器提示找不到 MCP | 安装 ZIP/DMG；如果把 MCP 放在了其他目录，手动修改客户端的 `command` |
| MCP 无法启动 | 检查文件路径，确认下载文件与本机系统和 CPU 架构匹配；Linux/macOS 还要检查执行权限 |
| `editor_not_running` | 打开编辑器并启用 Agent 连接，用同一系统用户运行客户端 |
| `choose_instance` | 用 `get_editor_state` 列出实例，再通过 `instance_id` 选择目标 |
| `protocol_incompatible` | 用同一个 Release 的程序替换编辑器和 MCP，重启后再连接 |
| 更新后仍显示旧工具 | 检查配置是否还指向旧路径，停止旧 MCP 进程后重新加载服务 |

测试时如果改过 `LOCALAPPDATA`、`XDG_RUNTIME_DIR` 或 `HOME`，编辑器和客户端要使用相同的会话目录配置，否则会找不到彼此。

## 工具一览

MCP 有 15 个工具，上下文、请求 ID 和异步轮询由桥接程序管理。同一文档的上下文过期时会刷新并重试一次，范围不变；切换文档或候选已失效时会报错。

| 工具 | 用途 |
| --- | --- |
| `help` | 查询操作参数、JSON Schema、示例和制图规则 |
| `get_editor_state` | 读取编辑器状态、当前地图、菱形合法坐标范围（`geometry`）、选区与撤销状态 |
| `query_map` | 查询材质、对象类型、INI、触发/脚本、VeraUI、对称映射及格子明细（`kind='cells'`） |
| `render_map` | 渲染指定逻辑格矩形区域的 PNG 预览图并直接返回给客户端 |
| `edit_terrain` | 地形、高地/悬崖、斜坡、桥梁、道路、水域、冰面、覆盖物、矿产、隧道与擦除 |
| `edit_objects` | 放置、撒点、笔刷、修改、移动、删除、重编号对象与航点 |
| `edit_region` | 区域复制、移动、镜像、删除、剪贴板粘贴与冰面生长 |
| `edit_map_settings` | 地图信息、房间选项、生产、玩家位数（2..120）、基地节点与 INI |
| `edit_mission` | 触发、脚本、小队、阵营、局部变量、模板/包导入导出、任务库与触发图 |
| `edit_ui` | VeraUI 控件/布局编辑与画板视图/截图 |
| `manage_document` | 新建/随机/打开/重载/恢复/关闭、缩放、撤销/重做、随机草稿与预览提交/丢弃 |
| `save_or_export` | 保存地图、导出高清预览、导入 UI PNG、导出原始文件或预览包 |
| `validate_and_playtest` | 检查地图问题，配置和运行试玩 |
| `editor_view` | 画布镜头、选区、工具/材质、剪贴板、路径/隧道草稿与多图层合成工作区 |
| `wasm_extension` | WASM 扩展项目创建/检查/构建、模块导入/导出/校验与文件监听 |

## 编辑地图

1. 先调用 `get_editor_state` 获取当前地图与 `geometry`（RA2 的 `Size` 是菱形可玩范围，不是矩形格子边界）。
2. 编辑前通过 `query_map` 查询可用材质或对象类型；不确定具体参数时调用 `help(topic=..., op=...)` 获取精确字段定义。
3. 直接调用 `edit_*` 工具，内联传入 `scope`（支持 `'whole_map'`、`'selection'` 或 `{rectangle: [[x1,y1],[x2,y2]]}`），默认立即应用（`mode='apply'`）；需要分步预览时传 `mode='preview'` 并用 `manage_document(op='apply_preview', preview_id=...)` 提交。
4. 地图修改可用 Ctrl+Z 或 `manage_document(op='undo')` 撤销。

### 查询地形素材

先调用 `query_map` 查询素材：

```json
{"kind":"terrain_catalog"}
```

查询沙地可加上 `"view":"materials","for_operation":"ground","filter":"沙地"`；按组或模板浏览用 `view='groups'` 或 `view='templates'`。目录按完整模板去重，默认每页 12 项，最多 24 项；文字超过 8 KiB 时会减少本页条目。翻页时带上返回的 `catalog_ref`、`next_offset` 和原筛选条件。

用返回的 `material_ref` 或 `template_ref` 调用 `query_map(kind='terrain_details', reference=...)`，查看用途、几何、锚点和参数。要看外观，用 `query_map(kind='terrain_atlas', references=[...])`，一次可传 1～24 个引用。图中数字是面板编号，绘制时仍使用查询返回的引用。

要看模板结构，使用 `mode='geometry'`：+x 向右，+y 向下，黄框为默认锚点，叉格为空槽，数字为相对高度，青色角标为坡面。格子太小时会省略数字，完整高度、锚点偏移和模板原点见详情。几何图不依赖完整外观图片，能否放置仍需检查当前地图。

绘制时，`ground`、`ground_fill` 可传 `material_ref`，`stamp` 可传 `template_ref`。不要同时传引用和旧的数字参数。切换资源或战区后，旧引用会返回 `stale_catalog`，重新查询即可。旧数字参数及 `terrain_materials`／`terrain_templates` 查询仍可用。

`stamp.cell` 填选中子块的位置。使用引用且省略 `subtile` 时会选用默认锚点，旧数字调用仍默认 `subtile=0`。`base_level` 是模板的基准高度。地图不保存外观 variant，变体的几何也必须与基础模板兼容。

### 判断素材能否使用

目录分类、工具支持和当前位置能否放置是三项独立信息。当前能力摘要会检查铺地和道路，其余类别的推荐操作仅供参考。图册展示资源原图，放置限制和光照以当前地图为准。

道路尽量用 `road` 自动选部件。它会检查图片和保存编号：缺少必需的平地部件时不可用，缺少可选坡道时只会减少 `slope_directions`。有些 Mod 模板看起来像道路，但只能手工 `stamp`。

悬崖、坡道、水域和桥的详情会列出操作、必填参数和帮助入口，资源支持标为 `unknown`。这些操作自己选择部件，调用时按各自参数填写。

### 预览并提交修改

改地形可以先传 `mode='preview'`，用 `render_map` 看效果后再提交。目录、详情和图册也可传 `preview_id`，查询该预览使用的资源，不会改变地图或撤销历史。

接着修改预览时，给 `edit_*` 传 `parent_preview_id`；查询或看图时传 `preview_id`。例如先预览高台，再基于它添加坡道，最后检查并提交新返回的预览。

单次操作用顶层 `op`，批量操作用 `operations`，两种写法只能选一种。

操作自身带有 `mode`、`scope` 或 `label` 等同名字段时，使用 `operations` 数组。例如预览设置高度：`{"mode":"preview","scope":{"rectangle":[[40,40],[45,45]]},"operations":[{"op":"height","mode":"set","change":{"op":"to","level":4}}]}`。

## 预览和查询结果

拿到 `preview_id` 后，可以看图、查询、校验，或用 `manage_document` 的 `preview_status`、`apply_preview`、`discard_preview` 查看状态、提交或丢弃。每个 MCP 进程最多保留 64 个预览，进程重启后需重新生成。

查询预览可以查看编辑区域以外的地图。`query_map.scope` 省略时查询整图，`render_map` 仍受单次渲染大小限制。结果包含预览中的全部修改，查询不会扩大修改范围。

编辑结果默认显示摘要。按 `response_details.arrays[].read` 给出的参数读取省略内容，下一页使用返回的 `next_arguments`。完整任务结果也可用 `manage_document(op='job_status', reference=plan_id或job_id, verbosity='full')` 获取；取消和释放结果分别用 `job_cancel`、`job_release`，传同一个 `reference`。

地图信息可先查询 `information_fields`，按返回的节名、键名和约束调用 `edit_map_settings` 的 `information` 操作。例如将 `Basic.StartingDropships` 设为 `1`、`General.DropshipDelivery` 设为 `Trigger`，再为任务添加动作 901。单位清单按输入顺序保存，购买上限与之逐项对应。试玩配置中的 `fog_of_war` 可设为 `map`、`on` 或 `off`，分别表示继承地图、开启或关闭遭遇战迷雾。

校验报告用 `validate_and_playtest(op='validation_report', job_id=..., section=..., offset=...)` 分页，试玩报告用 `op='playtest_report'`。扩展报告用 `wasm_extension(op='report', job_id=..., offset=...)`。自动读取的试玩、扩展和地图尺寸变更报告会按偏移拼接，并校验 SHA-256。

## MCP 范围

MCP 支持地图编辑、检查、试玩、保存导出和 WASM 扩展。资源库、战役项目管理、应用设置和批量地图发布仍在编辑器中操作。

## 验证接口

在仓库根目录构建并检查 MCP：

```powershell
cargo build --locked -p ra2-map-editor -p ra2-map-mcp
cargo test --locked -p ra2-map-mcp

# Windows
dotnet run tools/verify_agent.cs -- --protocol-only

# Linux/macOS
dotnet run tools/verify_agent.cs -- --protocol-only --bridge target/debug/ra2-map-mcp
```

程序输出在 `target/debug/`，Windows 文件名带 `.exe`。C# 脚本需要 .NET SDK 10.0.300 或更新版本；`--protocol-only` 检查工具清单、帮助和错误返回，无需打开编辑器。

检查实际地图操作时，给脚本传 `--game-dir`。先准备一个已启用 Agent 的测试编辑器，并让脚本继承它隔离的 `LOCALAPPDATA`。脚本会创建临时地图，检查预览、取图、编辑、撤销、保存和重开，不会启动游戏。
