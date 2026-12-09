# 开发与验证

[返回 README](../README.md)

构建环境和首次运行步骤见 [快速开始](../README.md#快速开始)。以下命令从仓库根目录执行，构建和验证产物写入 `target/`，不加入版本控制。

## 项目结构

| 路径 | 职责 |
| --- | --- |
| `src/` | 命令行与原生窗口启动 |
| `crates/document/` | 地图文档、序列化、事务与历史 |
| `crates/assets/` | 游戏资源读取与图像准备 |
| `crates/voxel/` | GPU / CPU 体素与静态深度适配 |
| `crates/scene/` | 地图场景、相机坐标换算、编辑算法、拾取与图片合成 |
| `crates/render/` | GPU 渲染、图集与视口 |
| `crates/io/` | 保存、恢复、导出、发布与试玩 |
| `@vera20k/sdk`（npm） | 上游 `YuriPlanet/wasm-sdk` 发布的 TypeScript/AssemblyScript SDK；引擎依赖不再包含 SDK 副本 |
| `crates/mission-wasm-build/` | 项目内 AssemblyScript 构建器，调用引擎 TSSDK |
| `crates/create-vera-app/` | AssemblyScript 任务项目模板 |
| `crates/ui/` | 共享本地化、主题、表单与补全控件、地图界面布局编辑和预览 |
| `crates/editing/` | 地图编辑控制器、地形和对象工具、手势、选择与编辑事务协调 |
| `crates/app/` | 窗口生命周期、工作台、资源刷新与地图和任务面板的应用流程 |
| `docs/` | 使用、命令行与开发文档 |
| `examples/` | 资源配置、发布预设和任务脚本示例 |
| `tools/` | 翻译检查与兼容验证工具 |

`app` 负责窗口、工作台、后台资源刷新与地图和任务面板的流程协调。地图编辑控制器位于 `ra2-map-editing`，统一处理工具选择、地形和对象手势、文档事务与历史提交；它通过 `ra2-map-ui` 使用共享表单控件、主题和本地化。`ui` 和 `editing` 都不依赖 `app`；相机坐标换算由 `scene` 共享，编辑工具不直接依赖 `render` 的 GPU 实现，原有 `ra2_map_render::camera` 路径继续导出同一类型。地图界面布局草稿与预览由 `ui` 提供，保存、历史、导航和试玩仍通过应用流程协调。

`editing` 中的记录、覆盖物和标记缓存对外只读，应用通过请求和确认方法管理保存与场景刷新，避免直接改写内部缓存。工具回归测试随控制器迁移；工作台、地图设置和任务流程的集成测试保留在 `app`。合成场景与编辑器夹具通过 `editing` 的 `test-support` feature 共享，不依赖另一个 crate 的私有测试模块。布局的源 section 索引与原始字节仍封装在 `ui` 内部。

## 可停靠工作区

`app/src/workspace.rs` 用 `egui_tiles` 管理工作区。布局树仅存储面板枚举，地图文档、草稿、选择、相机和 GPU 资源仍归原来的 `MapView` / `Editor` 管理。工具栏和状态栏保持固定，设置与确认窗口不进入布局树。

地图编辑和界面编辑各有桌面/紧凑两份布局；小于 1050 逻辑像素时将工具/检查器合并为标签页、素材置于左栏下方，不覆盖桌面布局。关闭面板仅记录用户隐藏偏好；地形工具的临时隐藏另行计算。布局按版本存入 eframe storage，恢复前验证节点、引用、唯一面板及分割比例，非法布局独立回退。烟测使用默认布局，不读写用户设置。

`Workspace::show` 是应用和工作台回归共用的入口；`workspace/tabs.rs` 只定制轻量标签的绘制与命中区域，选择与拖拽仍由 egui_tiles 管理。新增面板时应同步更新默认树、持久化验证、最小尺寸和本地化；不要把文档操作放入布局树，拖拽预览不得重复执行业务 UI。重点回归命令：

```powershell
cargo test --locked -p ra2-map-app docking_ -- --test-threads=1
cargo test --locked -p ra2-map-app map_view::layout_tests -- --test-threads=1
cargo test --locked -p ra2-map-app --features ui-test-video asset_library_docking -- --test-threads=1
```

最后一项在 `target/workspace-layout/` 输出中英文、宽屏和紧凑布局截图。详细设计及本轮验证记录保存在本地 `docs/workspace-layout.md`。

## 测试组织

单元测试跟随被测模块存放，使用 Rust 默认的模块查找规则。例如 `scene/src/height_tools.rs` 通过 `#[cfg(test)] mod tests;` 加载 `scene/src/height_tools/tests.rs`。跨多个场景服务的回归位于 `scene/src/tests/`，应用整体性能审计位于 `app/src/tests/`。不为本项目测试添加 `#[path]`，也不将需要私有状态的单元测试强行改成 crate 外部的集成测试。

较短、独立的测试可以保留在生产文件末尾。测试较多或涉及多个行为时，使用 `tests/mod.rs` 注册按行为划分的子模块；共享导入和套件内的 harness 可以留在入口文件中。新增用例应放入对应行为文件，避免继续堆积到综合测试文件。主要入口如下：

| 路径 | 覆盖范围 |
| --- | --- |
| `app/src/map_view/layout_tests/` | 画布模式、地形手势、面板布局与工作台操作 |
| `app/src/map_settings_ui/layout_workspace_tests/` | 界面层级、画布、素材选择、图片导入与保存 |
| `editing/src/editing/tests/` | 编辑事务、画刷、资源库、预览与保存恢复 |
| `editing/src/editing/cliff_edit/tests/` | 悬崖、道路、坡道、桥梁与修复手势 |
| `scene/src/tests/joining/` | 道路、岸线、水面与沿岸悬崖的组合回归 |

表中路径均相对于 `crates/`。共用夹具放在相应的 `test_support` 模块中，禁止从其他用例的 `tests` 模块借用。跨 crate 的编辑器、文档和资源夹具通过已有的 `test-support` feature 提供；应用的 CPU `MapView` 夹具由 `app::test_support` 统一提供，其实现位于 `map_view/test_support.rs`，以保留生产字段的私有性。

筛选测试时优先使用行为模块或稳定的用例名称。例如：

```powershell
just test-package ra2-map-editing --lib editing::cliff_edit::tests::polylines
just test-package ra2-map-app --lib map_settings_ui::layout_workspace_tests::saving
just test-package ra2-map-scene --lib tests::joining::roads
```

普通测试只使用合成资源。需要 GPU、真实游戏资源、外部工具或性能测量的测试保留明确的 `#[ignore = "原因"]`，按本文对应章节手动运行。整理目录时保留测试名称、断言、feature 条件和忽略标记；同步检查相对资源路径，以及通过 `--exact` 启动子测试的调用。

## 错误处理

以下约定适用于编辑器 workspace 中新增或修改的 Rust 代码，包括生产模块、后台任务和审计工具。沿用现有的 `anyhow`、`log` 和界面本地化设施；判断是否遵守规范时，应检查返回语义、错误链和失败后的状态，不能只看是否使用了 `?`。

### 返回值与错误类型

| 情况 | 约定 | 项目示例 |
| --- | --- | --- |
| 操作可能失败，调用方需要原因 | 返回 `anyhow::Result<T>`，通过 `?` 传播；输入校验使用 `ensure!`，无法继续的分支使用 `bail!` | 地图加载、保存、资源读取与图片导入 |
| 缺失本身是正常状态，查找不会失败 | 返回 `Option<T>`；`None` 表示未找到、未选择等正常结果 | 当前选中项、可选字段 |
| 缺失正常，但读取或解析可能失败 | 返回 `Result<Option<T>>`；仅约定的缺失条件变为 `Ok(None)`，权限、损坏及格式错误仍返回 `Err` | [`MapResources::read`](../crates/assets/src/map_resources.rs) |
| 调用方需要按失败类别决定是否重试或降级 | 使用实现 `std::error::Error` 的具体类型，通过错误类型或 `std::io::ErrorKind` 判断；需要跨层传播时可装入 `anyhow::Error` | [`ShoreGeometryError`](../crates/scene/src/shore_tools.rs) 只对几何拼接失败尝试另一种方案 |
| 返回值只表达是否有变化或是否接受请求 | 可使用 `bool`，但须明确 `false` 的含义；实际失败仍需单独返回或展示原因 | 无修改的提交、忙碌时未接受的请求 |

不要通过 `error.to_string().contains(...)`、中文文案或格式化后的错误链选择业务分支。只有调用方确实需要区分的错误类别才需要定义类型，不为每个模块机械添加一套错误枚举。

用户输入、地图或资源内容、文件系统、外部进程、网络及线程启动失败都属于可预期的运行时失败，不能用 `unwrap()`、`expect()`、`panic!()` 或 `unreachable!()` 处理。生产代码中的 panic 只用于可证明的内部不变量被破坏；调用处应能看出该不变量的保证，`expect` 文案说明违反的条件。测试与合成夹具可以使用 `unwrap` / `expect`，让意外失败直接使测试失败。不要用 `catch_unwind` 把业务错误包装成普通结果；[`MapDocument::atomic`](../crates/document/src/document.rs) 只处理返回的 `Err`，不保证 panic 时回滚。

### 传播与上下文

在能说明操作含义的层补充 `Context` / `with_context`，包含动作及相关路径、资源名、字段或记录标识；带格式化或其他计算的消息优先使用 `with_context`。简单透传层不重复包装同一句“操作失败”。例如可选文件的读取应明确区分缺失和失败，同时保留底层 IO 错误：

```rust
use anyhow::{Context, Result};
use std::{fs, io::ErrorKind, path::Path};

fn read_optional_file(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error)
            .with_context(|| format!("读取可选配置失败：{}", path.display())),
    }
}
```

不要在内部使用 `anyhow!(error.to_string())`、`bail!("{error}")` 或 `map_err(|error| error.to_string())` 替换原错误；这会丢失错误类型和原因链。需要增加上下文时保留原错误，直到 UI、CLI 报告或明确的文本协议边界才格式化为字符串。纯文本诊断通常使用 `format!("{error:#}")` 展示完整原因链；`{error}` 只有最外层消息，`{error:?}` 不作为面向用户的默认格式。

### 后台任务与界面边界

- 工作线程返回或发送 `Result<T>`；多种任务沿用带 `Result` 的完成事件，如 [`editor_io::Done`](../crates/io/src/editor_io.rs)。UI 接收结果后，才更新成功状态或生成错误提示，不把后台失败转换为默认的成功值。
- 启动线程本身也可能失败，应通过 `thread::Builder::spawn` 的 `Result` 反馈给调用方。界面中的一次性后台任务统一使用 [`ra2_map_ui::background::spawn`](../crates/ui/src/background.rs)，保留任务返回类型，并在任务完成或异常退出时唤醒界面。轮询时分别处理“尚未完成”“成功”“任务失败”和“工作线程断开”；只有 `TryRecvError::Empty` 表示继续等待，意外的 `Disconnected` 应结束等待并报告失败。对应实现见 [`art_import::Pending::start` / `poll`](../crates/ui/src/map_ui_layout/art_import.rs)。
- 用户取消文件选择、主动取消任务、切换文档后丢弃旧结果都是正常控制流。使用现有取消状态、文档身份、修订号或 generation 判断，避免显示失败通知，也不能把过期成功结果应用到新文档。窗口关闭后接收端已销毁时，发送完成消息失败可作为正常结束处理。
- 完成、失败或取消都要结束当前任务的 busy / saving 状态，恢复允许重试的界面。错误信息由发起操作的控制器或面板保存和展示；不要在每帧重绘时重复发起任务、弹窗或写同一条日志。
- 固定的界面提示使用 `tr!` 与具名占位符；地图名、路径、错误详情、引擎及外部工具诊断按原文作为参数传入，不翻译动态内容，不在资源层依赖当前界面语言。已有示例为 `tr!("保存失败：{e}", e = format!("{error:#}"))`。新增或修改提示时同步语言资源，具体约定见 [界面语言](../crates/ui/locales/README.md)。
- CLI 在命令边界形成报告和退出码，内层函数继续返回错误。批处理命令沿用现有约定：`0` 表示通过，`2` 表示逐地图校验、加载或输出失败，`1` 表示参数、初始化或报告 IO 失败；见 [命令行退出码](cli.md#退出码)。不要在库函数中调用 `process::exit`，也不要把诊断输出混入约定为 JSON 的标准输出。

### 日志、降级与忽略结果

由决定如何结束或恢复本次操作的边界负责记录日志；内层补充上下文并返回错误，避免每一层都“打印后再返回”。普通输入校验或用户取消通常只需界面反馈；可恢复的功能降级使用 `log::warn!`，关键操作失败可使用 `log::error!`，正常阶段与耗时使用 `info!`，细节使用 `debug!` / `trace!`。日志使用稳定的技术描述与相关标识，保留原因链，不把整份地图、脚本或敏感配置作为错误上下文输出。

使用 `.ok()`、`unwrap_or_default()`、`if let Ok(...)` 或 `let _ = ...` 前，必须确认丢弃的失败不影响操作正确性。允许的场景包括可选能力探测后有明确替代实现、退出时接收端已经消失，以及不影响主结果的临时文件清理；新增代码应在调用处说明原因。若后续流程或用户恢复需要知道失败，就必须传播错误、保存警告或在边界记录日志。不能吞掉地图加载、校验、保存和必要资源的错误；尤其不能把损坏的可选配置误当作未配置。

降级必须针对明确类别，并保证替代实现满足该操作的契约，例如 GPU 不可用时使用已有 CPU 体素渲染。恢复分支自身失败时仍需反馈；有限重试要有次数或退出条件，不能遇到任何错误都重试或无限等待。

### 失败后的状态与数据

编辑命令先完成校验或生成修改计划，再应用修改。需要组合多步修改时使用 `MapDocument::atomic`，或沿用 `edit_checkpoint` / `restore_edit`；失败后保留命令前已有的待提交编辑与历史，不用全局 `cancel()` 代替局部回滚，也不在 `atomic` 闭包中提交历史。只有全部必要步骤成功后才提交本次操作。

保存沿用 [`replace_map` / `replace_map_with_resources`](../crates/io/src/editor_io.rs) 的校验、同目录临时文件、外部修改检查、备份和配置回滚流程。失败不能覆盖原文件、更新已保存状态或误报成功。地图与 sidecar 等多份文件需要明确失败恢复顺序；原始失败与回滚失败同时发生时，要同时保留诊断信息并指出可恢复的文件。

成功保存的快照也可能早于当前文档，应按文档身份和保存请求携带的状态更新标记，保留保存期间的新修改。需要保留的完整临时文件或恢复快照不能当作无条件清理的垃圾。主操作已完成而非关键清理失败时，区分成功结果与附加警告，避免让用户误以为需要重复执行主操作。

### 评审与验证

新增或修改错误路径时，评审至少确认以下项目：

1. 返回值能否区分正常缺失、无变化、取消和实际失败；按类别恢复时是否使用类型判断。
2. 错误链是否保留，关键上下文是否足以定位输入或资源；提示是否符合本地化约定。
3. 后台任务是否处理启动失败、任务失败、断开、过期结果和重试后的状态恢复。
4. 文档、撤销历史、已保存标记和磁盘文件是否满足失败恢复约定；回滚失败是否可诊断。
5. 每个被忽略的结果是否确实可忽略；日志或通知是否只由负责处理结果的边界产生。

修改行为时补充相应错误路径测试，断言返回类别、错误链或稳定的操作上下文，并检查失败后数据与状态；不把操作系统错误文案的完整文本作为跨平台契约。可选配置应分别覆盖不存在与损坏，后台任务覆盖断开与过期结果，保存覆盖校验失败与外部修改，编辑覆盖失败回滚与既有待提交编辑保留。已有参考为 [`document/tests/history.rs`](../crates/document/src/document/tests/history.rs)、[`editor_io/tests.rs`](../crates/io/src/editor_io/tests.rs) 及 [`layout_workspace_tests/image_import.rs`](../crates/app/src/map_settings_ui/layout_workspace_tests/image_import.rs)。

先通过 `just test-package <package> --lib <filter>` 运行相关用例，再按变更范围执行 `just clippy` 与 `just test`；翻译提示变化时执行 `just check-i18n`。纯文档修改检查链接、示例与代码是否一致，不需要为此重复整套运行时测试。格式化仍统一使用 `just fmt` / `just fmt-check`。

## 测试与静态检查

```powershell
cargo test --locked --workspace -- --test-threads=1
cargo clippy --locked --workspace --no-deps --all-targets -- -D warnings
just fmt-check
dotnet run tools/check_i18n.cs
```

翻译校验与 `tools/` 中的验证脚本使用 C# 文件式应用，需要安装 .NET SDK 10.0.300 或更新版本（使用 .NET 11 SDK 时也需保留 .NET 10 运行时）。直接用 `dotnet run tools/<脚本名>.cs -- <参数>` 运行；具体用法见 [工具说明](../tools/README.md)。

格式化统一通过仓库根目录的 `justfile` 执行，需要安装 `just`；其他开发命令也可通过该文件运行。运行 `just` 或 `just --list` 查看全部命令：

| 命令 | 用途 |
| --- | --- |
| `just build` | 构建整个编辑器 workspace |
| `just run` | 启动编辑器，可在后面追加启动参数 |
| `just fmt` / `just fmt-check` | 格式化或检查编辑器代码，仅处理 workspace 中的包 |
| `just clippy` | 对整个 workspace 的所有目标执行严格 Clippy 检查 |
| `just clippy-package ra2-map-assets` | 仅检查指定 crate 的所有目标，包含测试 |
| `just test` | 单线程运行 workspace 测试 |
| `just test-package ra2-map-assets --lib` | 单线程运行指定 crate 的库测试，可追加测试名称筛选 |
| `just check-i18n` | 检查翻译键与占位符 |
| `just test-tools` | 单独运行 C# 验证工具的离线回归测试，不启动游戏，不包含在 `just check` 中 |
| `just check` | 依次检查格式、翻译、Clippy，并运行 Rust 测试；任一步失败即停止 |
| `just release` | 构建并打包编辑器 |

`just check` 覆盖上述四项 Rust 与翻译检查。任务 SDK、AssemblyScript 工具和引擎 UI 生命周期的验证仍按 Checks 工作流中的独立步骤执行。

推送分支或提交 PR 时，[Checks 工作流](../.github/workflows/checks.yml) 会在 Windows 上执行上述四项检查。CI 使用固定版本的 Rust 和引擎 Git 依赖，不需要游戏资源或 GPU；需要真实资源的忽略测试仍按下文手动执行。全目标 Clippy 包含审计示例，可检查引擎升级后的接口适配。

使用 `just fmt` 格式化代码，使用 `just fmt-check` 只检查格式，分别对应 `cargo fmt --all` 和 `cargo fmt --all -- --check`。两者覆盖整个编辑器 workspace，不修改下载的 Git 引擎依赖；新增或移除 workspace 成员时，无需维护额外的包列表。

体素适配层依赖引擎公开的 `vera20k-render` crate，不再通过 `#[path]` 编译引擎内部文件。引擎依赖由其工作区负责 lint；编辑器自身的适配代码接受上述严格检查。编辑器和引擎统一使用 wgpu 31.0.1；egui 0.38 系列通过根 Cargo.toml 的 `[patch.crates-io]` 固定到兼容 wgpu 31 的同一 Git 提交，避免测试、停靠库或字体加载器引入第二套 egui 类型。

界面本地化、消息编写和新增语言的步骤见 [语言资源说明](../crates/ui/locales/README.md)。语言切换、持久化与翻译占位符测试位于 `ra2-map-ui`，完整工作台的中英文布局回归位于 `ra2-map-app`。翻译检查递归扫描 `app`、`editing` 和 `ui` 的源文件。

## 对象编号分配性能

使用合成地图测量已有 100、1,000、3,000 条车辆记录时新增单条记录的耗时，无需游戏资源或 GPU：

```powershell
cargo run --locked -p ra2-map-document --example record_allocation_audit
```

输出 CSV，每种规模取 7 次中位数。每次从同一文档 fork，计时只包含 `add_record`，不含地图准备、fork、连刷占用检查和渲染。对比时使用相同构建配置；默认开发配置的结果不代表发布版本或完整界面性能。

## 折线悬崖资源检查

折线悬崖的真实素材检查可单独运行：

```powershell
cargo run --locked -p ra2-map-scene --example authoring_audit -- 'D:/Games/YR' target/cliff-polyline-audit ALL --polyline-only
```

检查六种环境，包含八方向开放崖壁、左右高侧、多段转角，以及顺逆时针与左右高侧的全部闭合组合；不支持悬崖的环境须拒绝生成。折点包含直角和斜向尖角，两类均覆盖四种旋转与两种高侧，逐一对照闭合轮廓的原生转角模板，并检查转角图像的不透明像素不会渲染成背景空洞，输出 `-detail.png` 局部图。右侧逆时针、左侧顺时针须生成坑，其余组合生成高台，外侧地面保持不变。保存 `.map`、CPU 静态预览和 `report.json`，验证保存重开、引擎地形重载及整笔撤销重做。开放折线逐格核对：只放置完整标准悬崖模板，未写入坡道或额外地面，模板以外的地形在引擎重载后保持不变。闭合轮廓另做像素覆盖检查，核对内部没有新增背景空洞。此检查不包含游戏内单位通行验证。交互回归通过 `cargo test --locked -p ra2-map-app -p ra2-map-editing -p ra2-map-scene --lib polyline` 运行，另覆盖低于 4 层挖坑须先抬高地面、外侧与基准不符时拒绝生成，以及 127 层外侧生成 123 层坑底的边界。

## 编辑后的场景刷新

文档提供事务目标与快照差异，普通任务段、已注册脚本/特遣部队/小队的已知字段，以及地图标题和作者等元数据可复用静态视觉场景。后台仍更新地图原文快照，保持标题、导出与编辑数据一致；GPU 实例、图集和视口绑定一并复用，诊断和任务标签按文档版本更新。仅 INI 的提交、撤销和重做不重建对象、小地图等空间缓存。

对象记录继续使用增量更新。地形、覆盖物、光照、House/国家、玩家/会话模式、规则、资源变化和未知扩展继续完整刷新；任务 ID 与类型、House 或安装规则段同名时也保守回退。光照预览配置变化不会复用旧视觉场景。

`LoadTimings.visual_reused` 标记完整视觉场景复用；此路径的 GPU 准备耗时和实例上传字节均为零。CPU 回归覆盖快照差异、撤销/重做、混合修改、资源刷新以及与完整重建的像素比较。以下测试另需本机 GPU，只使用合成资源，核对实际 GPU 和视口对象在任务编辑及历史操作间保持一致，光照编辑则重新绑定：

```powershell
cargo test --locked --workspace --lib mission_refresh_preserves_gpu_and_viewport_bindings_through_history -- --ignored
```

## 表单候选与连刷占用缓存

任务参数、AI 触发器和 CSV 引用控件共享 egui Context 内的候选列表。对象类型和国家候选按资源目录与语言缓存；引用和航点还依赖文档身份及 `edit_revision()`。修订计数覆盖未提交修改、取消、编辑检查点恢复、失败事务回滚、撤销/重做和结构替换，不能只以提交后的 `state_id` 判断有效性。CSF、声音等候选继续直接借用资源缓存，未知 Mod 值仍可自由输入。

文档的 `record_iter()` 和 `record()` 提供包含未提交修改的借用视图，编号分配、航点检查与占用索引无需克隆整张对象表。连刷开始时建立原有对象的占用索引，在当前笔中共享；新增占用由手势维护，Shift 回撤恢复该手势，取消或结束后丢弃索引。下一笔从当前文档重新建立，因此撤销、重做、重叠开关和新的资源配置会被重新读取。

以下 CPU 性能审计使用 1,000 / 3,000 条合成记录及候选，比较每次重建与缓存复用，输出 `target/step5-caches.json`：

```powershell
cargo test --locked --workspace --lib synthetic_candidate_and_occupancy_profile -- --ignored --nocapture
```

每项取 7 组、每组 20 次的平均耗时中位数。计时仅包含候选查询或单次放置校验，不包含地图准备、文档写入、整笔连刷和渲染；缓存首次建立的成本仍然存在。

## UI 交互录像

补全与表单快捷键的 `egui_kittest` 测试包含控件名称检查和缺字检查。安装 `ffmpeg` 并加入 PATH 后，可选择录制补全交互过程，MP4 写入 `target/ui-tests/recordings/`：

```powershell
$env:KITTEST_RECORD = '1'
cargo test --locked -p ra2-map-ui --features ui-test-video completion::tests -- --test-threads=1
Remove-Item Env:KITTEST_RECORD
```

## 真实资源验证

框架材质与六环境地图数据校验、普通 / 框架 PNG 对照，以及共享深度的 GPU / CPU 像素对照：

```powershell
cargo run --locked -p ra2-map-scene --example framework_audit -- 'D:/Games/YR' target/framework-audit
cargo run --locked -p ra2-map-render --example framework_gpu_audit -- 'D:/Games/YR' target/framework-audit/TEMPERATE.map target/framework-gpu-audit
```

审计检查框架材质的透明覆盖和几何、视图切换不修改地图，以及框架、光照和换色组合的 CPU / GPU 一致性。本机有 `marble.mix` 时也会报告各环境兼容的 FA2 原生框架模板数量。

悬崖编辑刷新审计对比 80×80、256×256 地图的缓存更新与完整重载耗时，覆盖放置、撤销和重做，并检查普通 / 框架像素、地形升高后的单位位置及旧 GPU 场景仍可使用。报告中的耗时包含场景构建和 GPU 准备，不包含 UI 调度及屏幕呈现：

```powershell
cargo run --locked -p ra2-map-render --example cliff_refresh_audit -- 'D:/Games/YR' target/cliff-refresh-audit
```

桥梁审计覆盖各环境的双方向混凝土桥与木桥、短跨度、临水悬崖和低桥，检查桥头两侧保持原有悬崖高度、端点吸附、保存重开及撤销重做，并导出地图、PNG 与报告。包含新城市环境木桥模板排列不同的情况；不支持悬崖的环境检查拒绝放置：

```powershell
cargo run --locked -p ra2-map-scene --example bridge_audit -- 'D:/Games/YR' target/bridge-audit
```

保留悬崖填高地和完整悬崖升降包含在 `authoring_audit` 中。`height-fill-before` / `height-fill-after` 输出同一崖线填高前后的地图和 PNG；审计还检查崖顶高度拾取、填充未跨过原边界、已有崖壁未改动、完整模板升高后的保存重开与撤销重做。可附加环境名称只检查该环境：

```powershell
cargo run --locked --offline -p ra2-map-scene --example authoring_audit -- 'D:/Games/YR' target/height-authoring-audit SNOW --height-only
```

该工具填充起点所在的同高度连通平地，遇到地图边缘或需改高的对象 / 覆盖物占地时整笔拒绝；不承诺自动修复原本破损的悬崖，也不代替游戏内通行验收。

`--height-only` 仅运行高度专项，省略则继续执行完整创作审计。`subtile-cliff-before-repair` / `subtile-cliff-repaired` / `subtile-cliff-filled` 复现旧子块画笔所有悬崖子块等高的状态，检查只修正子块高度后再填高内部；保留三阶段地图和 PNG。合成回归另覆盖零层地面、单独放置的不完整模板、重复涂刷不叠高、画笔预览与提交一致、修正时保留图块与冰字节、占用和高度越界拒绝。

环境参数 `ALL` 配合 `--height-only` 可检查全部环境。专项还逐一取样每个标准悬崖模板的每个有效子块，验证只含低侧的模板也返回正确崖顶；`cliff-height-census.json` 记录各模板的原始相对高度。库回归另检查平整保留崖壁高度、修正工具参数独立、单格 / 多格子块预览坐标、异常元数据拒绝，以及文档编辑和资源重载后的预览缓存更新。

FA2 风格刷平默认按下取高、拖动预览、松手整笔提交。地面升降与刷平共用 `flatten_tools` 的可塑地面表面图；普通升降按点击高度选取同高格，顶点模式按点击顶点的高度方向筛选。四 / 八方向顶点约束对应陡坡 / 普通坡面，闭合崖角的地面表面分开；Ctrl+Shift 强制塑形会允许重写结构地形，仍保护对象与覆盖物。该实现参考 FA2sp 的选格和坡面规则，未宣称逐图块结果相同；底层 `terrain_tools::height` 仍保留供其他调用方使用的游戏随机地图角点接口，界面连续地面升降不再调用该规则。

升降工具支持自定义层数和目标高度；`height_edit.rs` 缓存包含 LAT 的验证计划，预览和松手提交共用该计划。目标模式在 LAT 后核查全部可编辑选中格，避免跳过的高格意外降低；冲突时写入前拒绝。普通悬崖点击直接进入完整模板路径，Ctrl 八方向扩展相连同组悬崖；顶点和强制模式使用表面图。`fill_edit.rs` 支持矩形与 Ctrl 同类地表连通填充，缓存包含文档编辑版本和资源身份。放置高度、Alt 线段回撤、Ctrl+Shift 关闭 LAT 和刷平模式方向键临时升降均使用相同的文档事务；滚轮保持缩放地图。

真实资源 `authoring_audit -- ... ALL --height-only` 输出各环境的地图 / PNG、保存重开、引擎重载和撤销重做结果。除旧高度专项外，新增 `fa2-common-steep` / `vertex` / `force` / `ctrl-cliff-group` / `subtile-fixed-base` / `ctrl-ground-fill` 等用例。`fa2-flatten-drag-from-cliff` / `fa2-flatten-complete-interior` 继续检查从崖顶拖入内部和完整刷平。库回归另覆盖修饰键捕获、Alt 回撤、残缺模板拒绝、崖顶上限、背面负基准、方向键改高、滚轮缩放不改地图的真实画布事件；日志保存到 `target/fa2-common-cliff-tests.log` 和 `target/fa2-common-cliff-input-test.log`。这些检查证明本项目结果可保存、可撤销，不构成 FA2 双 GUI 同图对照。

体素适配通过固定版本引擎的 `vera20k-render` crate 复用 GPU 光栅器和 WGSL，在资源线程按最多 32 个朝向批量生成静态图，每批只提交、读回一次，供预览、拾取与地图图集共享。`UseBuffer` 等上游不支持的 GPU 路径直接复用 CPU 结果；车体、炮塔、炮管相交合成需要几何深度，因此整体走一次 CPU 路径，避免 GPU 绘制后再完整执行 CPU 光栅化。

使用真实资源验证 GPU 的 32 朝向像素、合成深度和 CPU 回退（测试会要求实际 GPU 执行，不能以回退代替）：

```powershell
$env:RA2_DIR = 'D:/Games/YR'
cargo test --locked -p ra2-map-assets --lib retail_voxel_gpu -- --ignored
```

建筑 SHP 炮塔在地图场景中保留独立绘制层：`TurretAnimYSort` 使用引擎的 lepton 排序键，`TurretAnimZAdjust` 与动画 ART 的 Y 偏移共同进入像素深度；建筑主体继续使用自身的深度形状。VXL 炮塔和炮管分别保留自身的裁剪框及深度起点，不合入建筑深度。SHP 物理帧为 32 向帧表值加 ART `Start`；`ShouldUseCellDrawer`、`AltPalette` 和 `UseNormalLight` 控制选色及换色。透明度按引擎选择 25/50/75% 档位，CPU 和 GPU 都进行 RGB565 掩码混色；GPU 在每个透明绘制项前读取已有画面，重叠透明炮塔按顺序累积。`Shadow=yes` 的非 Flat 炮塔使用所选物理帧加 SHP 总帧数的一半绘制阴影，保持独立裁剪，阴影不参与对象拾取。

缩略图、选择边界与放置提示保留合成图；放置/粘贴根据目标格的正负投影选取预解码的坐标相位，避免原始像素偏移与引擎 lepton 换算出现一像素差异。主体和炮塔均补偿 15 级以上地形的投影高度。CPU 回归覆盖新建地图有效起点高度区间、起始帧、选色/透明/阴影、正负排序、主体及邻近建筑/车辆遮挡、36 级高程、Flat 动画、地图两侧的偏移和移动后的撤销/重做。以下检查另外要求实际 GPU，只用合成资源，对比地图内规则覆盖后的画布像素、拾取与图片导出：

```powershell
cargo test --locked -p ra2-map-render --lib shp_turret_depth_and_y_sort_match_gpu_picking_and_export -- --ignored --test-threads=1
```

截图与报告写入 `target/shp-turret-depth-gpu/`，含 VXL 深度、起始帧、0/4/36 级高度、三档透明、重叠透明炮塔与独立阴影。该检查验证编辑器各路径一致及与引擎坐标/混色/深度函数的对应关系，不代表已完成原版游戏整屏像素对照。受损外观及其他建筑动画的完整独立排序仍属于既有静态场景范围。

传统预览的真实资源检查覆盖取景范围、起点及 PreviewPack 像素往返；高清导出检查会启动支持 `--map-picture` 的引擎并实际使用 GPU：

```powershell
cargo run --locked -p ra2-map-io --example radar_audit -- 'D:/Games/YR' target/radar-audit 'D:/Maps/test.map'
$env:RA2_DIR = 'D:/Games/YR'
$env:VERA20K_EXE = 'D:/Games/VERA20k/vera20k.exe'
cargo test --locked -p ra2-map-io --lib retail_engine_hd_preview_exports_the_current_snapshot -- --ignored
```

窗口测试需要本机游戏目录；地图、截图与报告只写入本地 `target/`。

```powershell
# 编辑、撤销 / 重做、恢复、保存、重开与截图
cargo run --locked -- --p2-smoke-test --game-dir 'D:/Games/YR' --new-map 80x80

# 随机地图真实资源验证，输出地图、预览图和报告
cargo run --locked -p ra2-map-scene --example random_map_audit -- 'D:/Games/YR' target/random-map-audit
```

随机地图审计还对比 2 / 30 人内陆湖泊和山地的区域大小 0 / 100，检查参数保存、地形变化和同种子复现；群岛覆盖 2 / 9 / 30 人的科技建筑开关，检查中立归属，并用固定的 2 人样本验证实际生成。扩展群岛可能没有起点空闲岛屿，不能要求每张图都有科技建筑；无起点区域的放置、占地和禁用时随机流另由合成回归覆盖。

窗口烟测的其他入口和输出目录参数见 `cargo run --locked -- --help`。格式校验和静态预览不能替代游戏运行时验证，当前功能边界见 [README](../README.md#当前范围)。

## AssemblyScript Wasm 任务验证

需要 Node.js >=22.15（含 npm）。以下命令在编辑器仓库根目录安装依赖并验证构建器；用户扩展项目需在各自根目录执行 `npm install`。编辑器不附带 Node.js 或编译器，构建时使用系统 Node.js 调用扩展项目内的 `@ra2-map-editor/mission-wasm-build`。

```powershell
npm ci
npm test --prefix crates/mission-wasm-build
cargo test --locked --offline -p ra2-map-io mission_project -- --test-threads=1
cargo test --locked -p ra2-map-app wasm_mission_ui -- --test-threads=1
node crates/mission-wasm-build/project-build.mjs crates/mission-wasm-build/engine-check/fixture target/assemblyscript-engine-check.wasm
cargo run --locked -- wasm-check target/assemblyscript-engine-check.wasm
cargo run --locked --manifest-path crates/mission-wasm-build/engine-check/Cargo.toml -- target/assemblyscript-engine-check.wasm --frames
# UI 模块分别检查客户端 ABI 和生产预算下的生命周期
node crates/mission-wasm-build/project-build.mjs crates/mission-wasm-build/engine-check/ui-fixture target/assemblyscript-ui-engine-check.wasm
cargo run --locked -- wasm-check --kind ui target/assemblyscript-ui-engine-check.wasm
cargo run --locked -p ra2-map-io --example wasm_ui_smoke -- target/assemblyscript-ui-engine-check.wasm --expect-log "ui lifecycle start=1 render=600 events=2 frame=599"
```

默认脚手架创建联合工程：根目录仅有一份 npm 依赖，`rules/` 与 `ui/` 使用独立 SDK 配置和入口，根 `package.json` 通过 `"vera": { "kind": "extension" }` 标识项目。根构建命令在临时目录完成两种产物后再发布；编辑器 `wasm-build` 还使用两个实际引擎 loader 校验 ABI，并在配置漂移时拒绝发布。地图中的“构建并嵌入”把两种模块合并为一次可撤销事务，成功后分别建立文件监听。单模块项目按 `vera.json` 构建对应模块。

任务项目使用 `@ra2-map-editor/mission-sdk@0.1.3` 和 `@ra2-map-editor/mission-wasm-build@0.1.3`，上游引擎 SDK 为 `@vera20k/sdk@0.1.0`。仓库使用根目录 npm workspace 和统一锁文件，包通过 `npm pack` 生成。`project-build.mjs` 调用包内 `vera20k build`，只在临时编译目录处理模块解析和计时器生命周期适配，不修改引擎源码或已安装包。引擎验收沿用生产导入白名单、预算及内存限制，不在测试时放宽。UI 验收运行真实 `ClientModule`，按启动、事件、渲染顺序执行 600 帧并核对回调计数；probe 只提供日志和帧号，不替代游戏中的节点绘制、玩家视野、网络消息或存储验证。

## 引擎版本管理

当前 VERA20k 依赖的固定提交记录在根目录 `Cargo.toml` 和 `Cargo.lock` 中。引擎和编辑器均不再提供 Ares 编译开关。原生任务 schema 支持 Ares，运行时遵从地图资源设置。

地图资源的 Auto / On / Off 传给资源加载和试玩。INI、include、扩展 CSF 跟随 AssetManager::ships_ares()，文档及后台操作保留打开时的解析选择。未选择资源叠加时，Auto 忽略仅安装在游戏根目录的 ares.mix。

静态车辆预览支持引擎已解析的 Ares `WaterImage`：水格且非桥上时选择替代体素，SHP 车辆保持原显示分派。体素几何来自替代类型，`UseBuffer` 来自实际类型；画布、像素拾取、导出、选择边界与粘贴提示共享选择。普通地面、桥上与无效引用保留原模型。此路径沿用编辑器已有的静态朝向和普通炮塔范围，不模拟卸矿、伪装、部署或索引炮塔的动态选择。

水面模型的 `TurretOffset` 取自生产 Rules owner 的替代类型 ART 段，文件名仍使用该类型的规则 `Image`。场景重建使用同一份覆盖物注册表，因此低桥等 `Land=Road` 覆盖物会改变模型选择。粘贴提示按即将写入的地形和覆盖物选择模型；水面复制到陆地、陆地复制到水面及同时粘贴桥面都有与提交结果对照的回归。

地图可在原文规则段设置 `SuperWeaponPerBuilding=yes` 与 `BuildLimit`，由共享引擎解析并在试玩中执行；它们是建筑类型规则，不是 `[Basic]` 或多人对话框字段，编辑器不把客户端的数量滑块写进地图。详见引擎[规则说明](https://github.com/YuriPlanet/vera20k/blob/1e8139d3c58bd43dedc072427c89d86930ff559c/docs/zh-CN/superweapon-limit.md)。

YR 与 Ares 使用相同构建；自动化测试通过运行时模式覆盖两种 INI 方言和试玩设置。INIs 的 include、继承、迭代键和覆盖策略由引擎解析器拥有。编辑器不重写这些规则；带继承/迭代键的地图保留只读预览和原文导出。常规物理键值地图按引擎选择有效行，空字段仍保留作为任务构建的显式清空请求。

编辑器在 `Cargo.toml` 中用完整 Git SHA 固定引擎，切换编辑器版本后可预先下载依赖：

```powershell
cargo fetch --locked
```

引擎由 Cargo 在缓存中管理；manifest 的 Git 提交与 `Cargo.lock` 共同构成可复现构建输入，无需本地引擎 checkout。

### 数据兼容版本与资源缓存

两类版本分别维护，不把引擎提交号当作数据兼容性判断：

- `crates/assets/src/profile.rs` 的 `SCHEMA_COMPATIBILITY_ID` 是显式兼容版本。仅当地图或资源解释规则发生不兼容变化时递增；与资源内容指纹组合，用于恢复数据、区域剪贴板和发布、试玩前的资源校验。修改注释、格式或升级兼容的引擎版本不改变它。
- `crates/assets/src/resource_cache.rs` 的 `RESOURCE_VIEW_VERSION` 控制生成资源缓存。改变编辑器的资源装配逻辑时递增；缓存键还包含锁定的引擎 Git source，确保引擎升级后重新生成 INI、地形等派生产物，不影响数据兼容版本。

从旧的源码哈希式 schema 切换后，旧恢复数据仍可读取，但可能需要刷新资源；旧区域剪贴板需重新复制。不把未知的旧指纹自动认定为兼容。
