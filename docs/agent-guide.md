# Agent 使用说明

Agent 客户端通过 MCP 连接地图编辑器，可以编辑、检查、试玩和保存地图，也可以管理地图使用的 WASM 扩展。模型和聊天记录由客户端管理。

## 连接

1. 将编辑器和 `ra2-map-mcp.exe` 放在同一目录。
2. 在编辑器右上角打开 **Agent**，启用连接并复制配置。
3. 将配置添加到客户端，然后重新加载 MCP 服务。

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

每个客户端使用固定且唯一的 `client-id`。同时运行多个编辑器时，调用 `get_editor_state(list_sessions=true)` 查看实例，再传入 `instance_id` 绑定目标编辑器。

## MCP 工具设计（15 个高内聚工具）

MCP 服务自动管理上下文（`context_id`）、幂等请求 ID（`request_id`）和异步任务轮询。同一文档的上下文过期时，只刷新原有固定范围并重试一次；切换地图或候选失效时返回错误。

这是一项不兼容的公开接口变更：旧工具名已移除。更新程序后重启 MCP 客户端，使其重新获取工具清单。编辑器内部的 RPC 合同仍供桥接层和 GUI 使用，不属于公开 MCP 工具。

| 工具 | 用途 |
| --- | --- |
| `help` | 按需查询各领域操作清单、精确 JSON Schema、示例与 RA2 制图规范 |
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
| `save_or_export` | 一步完成保存地图、高清预览导出、UI PNG 导入、原始文件/预览包导出 |
| `validate_and_playtest` | 地图校验（自动返回摘要与问题列表）以及试玩配置、准备、启动与控制 |
| `editor_view` | 画布镜头、选区、工具/材质、剪贴板、路径/隧道草稿与多图层合成工作区 |
| `wasm_extension` | WASM 扩展项目创建/检查/构建、模块导入/导出/校验与文件监听 |

## 推荐工作流

1. 先调用 `get_editor_state` 获取当前地图与 `geometry`（RA2 的 `Size` 是菱形可玩范围，不是矩形格子边界）。
2. 编辑前通过 `query_map` 查询可用材质或对象类型；不确定具体参数时调用 `help(topic=..., op=...)` 获取精确字段定义。
3. 直接调用 `edit_*` 工具，内联传入 `scope`（支持 `'whole_map'`、`'selection'` 或 `{rectangle: [[x1,y1],[x2,y2]]}`），默认立即应用（`mode='apply'`）；需要分步预览时传 `mode='preview'` 并用 `manage_document(op='apply_preview', preview_id=...)` 提交。
4. 地图修改可用 Ctrl+Z 或 `manage_document(op='undo')` 撤销。

地形编辑先查询当前资源支持的操作和素材：

```json
{"kind":"terrain_catalog"}
```

以上参数传给 `query_map`。继续用 `{"kind":"terrain_catalog","view":"materials","for_operation":"ground","filter":"沙地"}` 找铺地材质，或用 `view='groups'`、`view='templates'` 浏览完整模板。目录按完整模板去重，默认每页 12 项、最多 24 项，条目文字预算为 8 KiB，超限会减少本页条目；后续页必须携带首屏返回的 `catalog_ref` 和 `next_offset`，也应保留原筛选条件。

从结果复制 `material_ref` 或 `template_ref`，传给 `query_map(kind='terrain_details', reference=...)` 查看用途、几何、锚点和操作参数。`query_map(kind='terrain_atlas', references=[...])` 接受 1..24 个返回的引用，提供一张完整模板外观 PNG 和面板映射。图中的数字只是本张图的面板编号，不能用作素材编号；无视觉能力的客户端可继续读取文字详情。

特殊模板可再请求 `query_map(kind='terrain_atlas', references=[...], mode='geometry')`：逻辑网格的 +x 向右、+y 向下，黄框标出默认锚点，叉格表示空槽，格内数字为相对高度，青色角标表示坡面。它不是等距外观图；格子过小时会省略高度数字，完整数值见详情。详情同时提供锚点偏移、模板原点与高度计算规则。几何图不要求外观图片齐全，也不证明模板能够放置。

`edit_terrain` 的 `ground`、`ground_fill` 可用 `material_ref` 代替 `material`；`stamp` 可用 `template_ref` 代替 `tile_id`／`variant`。两种选择方式互斥。引用绑定资源版本和战区，资源切换后返回 `stale_catalog`，需要重新查询。旧数字参数和 `terrain_materials`／`terrain_templates` 查询仍兼容。

`stamp.cell` 是选中子块的地图位置，不一定是模板原点。使用引用且省略 `subtile` 时，默认选用详情返回的有效锚点；旧数字调用仍默认 `subtile=0`。`base_level` 指模板基准高度。地图不保存视觉 variant，外观变体能否放置还取决于它是否兼容基础模板的几何。

目录里的分类来源、实际工具支持和当前位置适用性分别返回。道路能力来自现有规划器的完整配套检查，并非按名字判断。优先用 `road` 自动选部件；外观像道路的模组模板也可能只能手工 `stamp`。当前能力摘要检测铺地及道路，其他类别的推荐操作只作使用引导。图册是资源原始外观，不能证明当前地图上可以放置，也不代表当前地图光照。

道路配套检查同时验证图片和保存编号；缺少必需的平地部件时不报告支持，缺少可选坡道时仅减少 `slope_directions`。悬崖、坡道、水域和桥的详情提供对应领域操作、必填输入和帮助入口，并标记 `resource_support='unknown'`；这些操作自行选择部件，不能把正在查看的 `template_ref` 当作其参数。

地形建议先用 `mode='preview'`，通过 `render_map` 和查询检查，再提交同一个预览。目录、详情、图册均支持 `preview_id`，读取该候选的资源快照；不会修改地图、脏标记、撤销历史、选区或候选写入范围。

继续编辑候选时，`edit_*` 使用 `parent_preview_id`；读取候选时，`query_map`／`render_map` 使用 `preview_id`。例如先生成高台预览，再以该预览作为 `parent_preview_id` 添加坡道，检查并提交最后返回的预览。

一次编辑调用只使用顶层 `op` 或 `operations` 数组中的一种写法；批量操作中的字段仍会按精确业务合同校验。

操作自身带有 `mode`、`scope` 或 `label` 等同名字段时，使用 `operations` 数组。例如预览设置高度：`{"mode":"preview","scope":{"rectangle":[[40,40],[45,45]]},"operations":[{"op":"height","mode":"set","change":{"op":"to","level":4}}]}`。

## 查看候选与完整结果

预览返回的 `preview_id` 可用于 `render_map`、`query_map`、校验，以及 `manage_document` 的 `preview_status`、`apply_preview`、`discard_preview`。预览句柄由当前 MCP 进程保存，最多保留 64 个；重启客户端后需要重新生成预览。

查询预览时，读取范围独立于编辑范围：`query_map` 的 `scope` 可选择地图内任意合法格子，省略时默认整张地图；`render_map` 可查看任意合法区域，仍受单次渲染大小限制。结果来自原地图叠加该预览的全部修改，查询不会扩大已有预览的写入范围。

编辑结果默认返回摘要。`response_details.arrays[].read` 给出的调用使用公开工具，可直接读取被省略的数组；继续使用返回的 `next_arguments` 分页。也可调用 `manage_document(op='job_status', reference=plan_id或job_id, verbosity='full')` 获取完整结果。`job_cancel` 和 `job_release` 用同一个 `reference` 管理未完成工作及保留结果。

校验报告可用 `validate_and_playtest(op='validation_report', job_id=..., section=..., offset=...)` 分页；试玩报告使用 `op='playtest_report'`。扩展报告使用 `wasm_extension(op='report', job_id=..., offset=...)`。自动读取的试玩、扩展和地图尺寸变更报告会按返回偏移拼接并校验 SHA-256。

## MCP 范围

MCP 面向地图制作、检查、试玩、交付和 WASM 扩展。通用资源浏览、战役项目管理、应用设置、批量地图发布和通用事件控制不属于 MCP 接口。

## 验证接口

运行 `cargo test -p ra2-map-mcp` 检查参数合同和编排回归；运行 `dotnet run tools/verify_agent.cs -- --protocol-only` 检查实际 stdio 程序的 15 工具清单、帮助与错误返回，不要求启动编辑器。

完整地图流程使用同一个脚本的 `--game-dir` 模式，需要调用者准备已开启 Agent 的独立测试编辑器，并继承其隔离的 `LOCALAPPDATA`。它会创建临时地图，验证预览、取图、编辑、撤销/重做、保存和重新打开；不会启动游戏。旧版 `verify_agent_*.cs` 已移除，不再维护旧协议验收入口。
