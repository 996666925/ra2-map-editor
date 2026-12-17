# Agent 使用说明

Agent 客户端通过 MCP 连接地图编辑器，可以编辑、检查和保存地图，也可以管理地图使用的 WASM 扩展。模型和聊天记录由客户端管理。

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

每个客户端使用固定且唯一的 `client-id`。同时运行多个编辑器时，先用 `editor_list_sessions` 查看实例，再在 `editor_get_context` 中传入目标 `instance_id`。

## 使用地图工具

编辑前先读取地图状态和上下文。RA2 的 `Size` 是菱形可玩范围，不是矩形格子边界；坐标使用逻辑格。按上下文返回的 `map.geometry.boundary` 和 `cell_grid_side` 判断有效范围，`scope.bounds` 只是外接矩形。

地形和断崖使用 `terrain_edit`，对象和航点使用 `objects_edit`，区域使用 `region_edit`。需要预览时，地图图片会返回给客户端；编辑器不会另开预览窗口。地图修改可用 Ctrl+Z 或 `history_step` 撤销。

## WASM 扩展

扩展工具可以创建、检查和构建项目，也可以导入、导出和管理地图使用的 WASM 模块。任务结果通过 `editor_job` 和 `editor_extension_report` 查看。

## MCP 范围

MCP 面向地图制作、检查、交付和 WASM 扩展。通用资源浏览、战役项目管理、应用设置、批量地图发布和通用事件控制不属于 MCP 接口。
