# 界面语言与翻译

编辑器默认使用简体中文。在 **设置 → 语言 / Language** 选择 **English** 或 **简体中文** 后，界面立即刷新。语言选择保存在本机，重启时恢复。配置缺失、损坏或无法识别时使用简体中文。切换语言不会改动地图或草稿。

## 分工

[rust-i18n](https://docs.rs/rust-i18n/) 在编译时合并并打包资源。运行时由 `rust_i18n::t!` 按指定语言查找消息并处理回退，`rust_i18n::replace_patterns` 负责替换参数。编辑器的 `tr!` 在调用前检查 ID 和参数，并从当前窗口或后台任务中取得语言。

## 添加或修改文案

翻译保存在 `locales/<模块>/<语言>.json`。每个文件的顶层对象与目录同名。例如 `common.waypoint_number` 对应下列两个条目。

**`locales/common/zh-CN.json`**

```json
{ "common": { "waypoint_number": "航点 %{start}" } }
```

**`locales/common/en.json`**

```json
{ "common": { "waypoint_number": "Waypoint %{start}" } }
```

在 Rust 中使用稳定的模块名和消息名。修改措辞时保留 ID。相同词语在不同语境下需要不同译法时，给它们不同的 ID。

```rust
use ra2_map_i18n::{deferred, tr};

ui.button(tr!(common.save));
ui.label(tr!(common.waypoint_number, start = waypoint));
let tooltip = deferred!(common.waypoint_number, start = waypoint);
```

无参数的 `tr!` 返回静态字符串，有参数时返回 `String`。传入已排好格式的数值、文件名或原始数据。各语言可以调整占位符的位置，名称和出现次数必须一致。参数内容不会被再次解析。

* `build.rs` 通过 rust-i18n 读取资源并生成调用签名，Rust 编译器会指出不存在的 ID、漏传、多传或重复的参数。生成结果只保存在 Cargo 构建目录中。
* `deferred!` 保存 ID，并在创建时把参数转成字符串。传入文件名、数值等原始参数，显示时再调用 `to_string()`。如果参数本身需要翻译，或需要在解码器释放前组合多段说明，可用 `LocalizedString::new` 缓存各语言的显示结果。闭包只做文案拼接，资源读取和解码留在外面。
* `source!` 为现有静态表和撤销历史提供默认语言的原始标签。只有这些兼容字段在显示时需要 `text(label)`。当多个 ID 具有相同的中文文案时，构建脚本不会生成该文案的 `SOURCE`，以免反查时用错译文。此时和新增控件一样，直接按 ID 使用 `tr!`。例如弹窗的“关闭”用 `common.close`，开关的“关闭”用 `common.off`。
* INI 键、资源 ID、地图名、任务正文、脚本源码、Mod 名称、协议值以及外部工具诊断均保留原样。
* 折叠面板和输入框用固定标识、字段键或列号保存状态。显示标签只用于界面。写入地图的模板默认名和业务判断需要单独定义，避免修改译文时改变地图内容或引用目标。

## 窗口和后台任务

`crates/ui/src/i18n.rs` 管理各 egui Context 的语言和设置持久化。初始化、`logic`、`ui` 通过 `enter(language)` 建立当前线程的语言作用域。查询时显式传递区域代码给 rust-i18n。请勿调用进程级 `set_locale`，以免影响其他窗口。

`ra2_map_ui::background::spawn` 自动传递提交任务时的语言。复用工作线程时，随请求保存 `selected_language()`，处理时用 `let _language = enter(request.language);` 进入作用域。已有通知保留生成时的语言。需要随语言变化的缓存可延迟翻译，或将语言加入缓存键。

跨线程返回错误时，可以用 `.with_context(|| deferred!(preview.write_png))` 保留消息，等界面收到结果再统一格式化错误链和提示前缀。子进程协议如果只返回字符串，语言作用域需要覆盖错误格式化和响应编码。

## 添加语言和验证

1. 在每个模块下新增相同语言代码的文件，例如 `locales/common/ja.json`，翻译所有消息。
2. 在 `src/lib.rs` 的 `Language`、`Language::index` 和 `LANGUAGES` 注册序列化代码、数组位置和原生名称。保留中文作为未知设置的回退项。
3. 执行以下检查。

```powershell
just check-i18n
just test-tools
cargo test --locked -p ra2-map-i18n
cargo test --locked --workspace -j 2 -- --test-threads=1
```

检查器会比较各语言的模块、ID、重复键和占位符，扫描启动入口和工作区常用控件中的硬编码中文。Rust 测试会逐条对照打包的译文和源文件，并验证动态标签、窗口语言、后台请求、历史记录和数据保留。
