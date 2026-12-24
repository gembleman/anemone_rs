use super::*;
use crate::config::TextAlign;

#[test]
fn hit_rects_cover_the_drawn_ink_outline_and_shadow() {
    let style = TextRenderStyle {
        font_size: 48,
        font_face: "Malgun Gothic".into(),
        font_style: 2,
        text_align: TextAlign::Left,
        color: 0xffff_ffff,
        outline1_size: 3,
        outline1_color: 0xff11_1111,
        outline2_size: 2,
        outline2_color: 0xff22_2222,
        shadow_enabled: true,
        shadow_color: 0xff33_3333,
        shadow_offset_x: 4,
        shadow_offset_y: 5,
    };
    let text = "fj 『자막』 ffj";
    let (origin, max_width) = (100.0, 800.0);
    let mut renderer = D2DRenderer::new().unwrap();
    let rects = renderer
        .compute_text_line_rects(
            MeasureSlot::Translation,
            text,
            &style,
            TextBox {
                x: origin,
                y: origin,
                max_width,
                max_height: 600.0,
            },
            style.hit_inflate(),
        )
        .unwrap()
        .to_vec();
    let layout = renderer
        .get_or_create_layout(
            MeasureSlot::Translation,
            text,
            &style,
            max_width,
            crate::d2d::MEASURE_MAX_HEIGHT,
        )
        .unwrap();
    let mut metrics = DWRITE_TEXT_METRICS::default();
    let overhang = unsafe {
        layout.GetMetrics(&mut metrics).unwrap();
        layout.GetOverhangMetrics().unwrap()
    };
    let outline = 5.0;
    let left = origin - overhang.left.max(0.0) - outline;
    let top = origin - overhang.top.max(0.0) - outline;
    let right = origin + metrics.width.max(max_width + overhang.right) + outline + 4.0;
    let bottom = origin + metrics.height + outline + 5.0;

    let bounds = rects
        .iter()
        .fold((i32::MAX, i32::MAX, i32::MIN, i32::MIN), |all, rect| {
            (
                all.0.min(rect.left),
                all.1.min(rect.top),
                all.2.max(rect.right),
                all.3.max(rect.bottom),
            )
        });
    assert!(bounds.0 as f32 <= left, "{bounds:?} left {left}");
    assert!(bounds.1 as f32 <= top, "{bounds:?} top {top}");
    assert!(bounds.2 as f32 >= right, "{bounds:?} right {right}");
    assert!(bounds.3 as f32 >= bottom, "{bounds:?} bottom {bottom}");
}
