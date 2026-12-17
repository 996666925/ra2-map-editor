//! Help text shared with Agent discovery.
use crate::{editing, i18n::tr};
use serde::Serialize;
#[derive(Serialize)]
pub(crate) struct Section {
    title: String,
    lines: Vec<String>,
}
pub(crate) fn sections() -> Vec<Section> {
    vec![
Section { title: tr!("地图导航").into(), lines: vec![
                    tr!("中键 / 右键拖动，或空格 + 左键拖动：平移地图"),
                    tr!("滚轮：围绕鼠标缩放；Home：适应地图；1：原始像素比例"),
                    tr!("F2：切换 2D 地形视图，铺平地形并显示高度与模板边界；对象与区域工具自动返回立体视图"),
                    tr!("Ctrl+F：框架模式，同步简化画布、地形素材栏和放置预览；与 2D 地形互斥"),
                    tr!("F：定位当前对象或格子；小地图单击 / 拖动：快速定位"),
                ].into_iter().map(String::from).collect() },
Section { title: tr!("工具切换").into(), lines: { let mut lines=editing::interaction::TOOL_KEYS.iter().map(|(_,tool,key)|format!("{key}  —  {}: {}",tool.name(),tool.hint())).collect::<Vec<_>>();
lines.push(tr!("B  —  地形画笔；G  —  铺地；C  —  围合悬崖；H  —  矩形高台").into());
lines.push(tr!("[ / ]  —  缩小 / 放大子块、矿石和覆盖物画笔").into()); lines } },
Section { title: tr!("选择与编辑").into(), lines: vec![
                    tr!("Shift + 框选：添加；Alt + 框选：减去；按下鼠标时确定本笔方式"),
                    tr!("Shift + 放置 / 对象 / 资源画笔：锁轴；连续坡面工具 Shift 陡坡，A 顶点模式"),
                    tr!("Ctrl+C / X / V：复制 / 剪切 / 粘贴区域；Ctrl+D：克隆选中对象"),
                    tr!("Delete：删除选中对象或当前区域所选数据层"),
                    tr!("Esc / 右键：取消当前绘制或放置；空闲时 Esc 返回选择工具"),
                    tr!("Ctrl+Z：撤销；绘制中先取消本笔，保留上一笔；Ctrl+Y / Ctrl+Shift+Z：重做"),
                    tr!("右键单击：常用操作菜单；右键拖动：平移地图"),
                ].into_iter().map(String::from).collect() },
Section { title: tr!("文件与试玩").into(), lines: vec![
                    tr!("Ctrl+N / O：新建 / 打开地图"),
                    tr!("Ctrl+S / Ctrl+Shift+S：保存 / 另存为；地形模式 F5/F6/F7：升高 / 降低 / 平整；其他模式 F5：试玩"),
                    tr!("对象属性、任务参数和光照结束输入后自动生效；撤销可恢复修改"),
                    tr!("编辑文字、下拉菜单和浮动设置窗口时，地图工具快捷键暂停"),
                    tr!("窗口失去焦点时取消未完成的一笔，已完成的修改保留"),
                ].into_iter().map(String::from).collect() },
    ]
}
pub(crate) fn show(ui: &mut eframe::egui::Ui) {
    for section in sections() {
        ui.heading(section.title);
        for line in section.lines {
            ui.label(line);
        }
        ui.separator();
    }
}
