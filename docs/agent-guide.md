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

例如，先用 `query_map(kind='terrain_materials')` 确认材质编号，再调用：

```json
{"op":"ground","material":1,"auto_lat":true,"scope":{"rectangle":[[40,40],[55,55]]}}
```

以上参数传给 `edit_terrain`。一次调用只使用顶层 `op` 或 `operations` 数组中的一种写法；批量操作中的字段仍会按精确业务合同校验。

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
