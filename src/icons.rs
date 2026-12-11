//! Small vector icons: no dependency on installed icon fonts or desktop themes.
use egui::{Color32, Pos2, Response, Sense, Stroke, Ui, Vec2};
#[derive(Clone, Copy)]
pub enum Icon {
    Open,
    Save,
    Rotate,
    Scale,
    Mirror,
    Nest,
    Check,
    Export,
    Fit,
    Reload,
    Copy,
    Eye,
    Trash,
    Keepout,
    Undo,
    Redo,
}
pub fn button(ui: &mut Ui, icon: Icon, label: &str, tooltip: &str, enabled: bool) -> Response {
    let font = egui::FontId::proportional(17.);
    let text_width = ui
        .painter()
        .layout_no_wrap(label.into(), font.clone(), Color32::WHITE)
        .size()
        .x;
    let width = if label.is_empty() {
        36.
    } else {
        42. + text_width
    };
    let enabled = enabled && ui.is_enabled();
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 36.), Sense::click());
            let fill = if response.hovered() {
                Color32::from_rgb(65, 89, 105)
            } else {
                if enabled {
                    Color32::from_rgb(43, 58, 70)
                } else {
                    Color32::from_rgb(25, 31, 37)
                }
            };
            ui.painter().rect_filled(rect, 4., fill);
            let color = if enabled {
                Color32::from_rgb(234, 244, 250)
            } else {
                Color32::from_rgb(88, 102, 113)
            };
            paint(ui.painter(), icon, rect.min + Vec2::new(8., 8.), 20., color);
            if !label.is_empty() {
                ui.painter().text(
                    rect.min + Vec2::new(34., 18.),
                    egui::Align2::LEFT_CENTER,
                    label,
                    font,
                    color,
                );
            }
            response
        })
        .inner;
    response
        .on_hover_text(tooltip)
        .on_disabled_hover_text(tooltip)
}
pub fn paint(p: &egui::Painter, icon: Icon, origin: Pos2, size: f32, color: Color32) {
    let pt = |x: f32, y: f32| origin + Vec2::new(x, y) * (size / 16.);
    let stroke = Stroke::new(1.5_f32, color);
    let line = |a: (f32, f32), b: (f32, f32)| {
        p.line_segment([pt(a.0, a.1), pt(b.0, b.1)], stroke);
    };
    let path = |points: &[(f32, f32)]| {
        p.add(egui::Shape::line(
            points.iter().map(|(x, y)| pt(*x, *y)).collect(),
            stroke,
        ));
    };
    match icon {
        Icon::Open => {
            path(&[
                (1., 13.),
                (1., 3.),
                (6., 3.),
                (8., 5.),
                (15., 5.),
                (12., 13.),
                (1., 13.),
                (4., 7.),
                (14., 7.),
            ]);
        }
        Icon::Save => {
            path(&[
                (2., 1.),
                (12., 1.),
                (15., 4.),
                (15., 15.),
                (2., 15.),
                (2., 1.),
            ]);
            path(&[(5., 1.), (5., 6.), (11., 6.), (11., 1.)]);
            path(&[(5., 15.), (5., 10.), (12., 10.), (12., 15.)]);
        }
        Icon::Undo | Icon::Redo => {
            let point = |x, y| {
                pt(
                    if matches!(icon, Icon::Redo) {
                        16. - x
                    } else {
                        x
                    },
                    y,
                )
            };
            p.add(egui::epaint::CubicBezierShape::from_points_stroke(
                [
                    point(7., 14.),
                    point(16., 14.),
                    point(16., 5.),
                    point(8., 5.),
                ],
                false,
                Color32::TRANSPARENT,
                stroke,
            ));
            p.line_segment([point(8., 5.), point(2., 5.)], stroke);
            p.add(egui::Shape::line(
                vec![point(5., 2.), point(2., 5.), point(5., 8.)],
                stroke,
            ));
        }
        Icon::Rotate | Icon::Reload => {
            let end = std::f32::consts::TAU - 0.4;
            let points = (0..=40)
                .map(|i| {
                    let t = 0.75 + i as f32 / 40. * (end - 0.75);
                    pt(8. + 6. * t.cos(), 8. + 6. * t.sin())
                })
                .collect();
            p.add(egui::Shape::line(points, stroke));
            let tip = Vec2::new(8. + 6. * end.cos(), 8. + 6. * end.sin());
            let tangent = Vec2::new(-end.sin(), end.cos());
            let normal = Vec2::new(-tangent.y, tangent.x);
            let base = tip - tangent * 3.5;
            let left = base + normal * 2.;
            let right = base - normal * 2.;
            path(&[(left.x, left.y), (tip.x, tip.y), (right.x, right.y)]);
        }
        Icon::Scale => {
            line((2., 14.), (14., 2.));
            path(&[(8., 2.), (14., 2.), (14., 8.)]);
            path(&[(2., 8.), (2., 14.), (8., 14.)]);
        }
        Icon::Mirror => {
            line((8., 0.), (8., 16.));
            path(&[(1., 13.), (5., 3.), (5., 13.), (1., 13.)]);
            path(&[(15., 13.), (11., 3.), (11., 13.), (15., 13.)]);
        }
        Icon::Nest => {
            for (a, b) in [
                ((1., 1.), (7., 7.)),
                ((9., 1.), (15., 5.)),
                ((1., 9.), (7., 15.)),
                ((9., 7.), (15., 15.)),
            ] {
                p.rect_stroke(
                    egui::Rect::from_min_max(pt(a.0, a.1), pt(b.0, b.1)),
                    1.,
                    stroke,
                    egui::StrokeKind::Inside,
                );
            }
        }
        Icon::Check => {
            p.circle_stroke(pt(8., 8.), 7. * size / 16., stroke);
            path(&[(4., 8.), (7., 11.), (12., 5.)]);
        }
        Icon::Export => {
            path(&[(2., 6.), (2., 15.), (14., 15.), (14., 6.)]);
            line((8., 11.), (8., 0.));
            path(&[(4., 4.), (8., 0.), (12., 4.)]);
        }
        Icon::Fit => {
            for (x, y, dx, dy) in [
                (1., 1., 1., 1.),
                (15., 1., -1., 1.),
                (1., 15., 1., -1.),
                (15., 15., -1., -1.),
            ] {
                path(&[(x, y + 5. * dy), (x, y), (x + 5. * dx, y)]);
            }
        }
        Icon::Copy => {
            p.rect_stroke(
                egui::Rect::from_min_max(pt(1., 1.), pt(11., 11.)),
                1.,
                stroke,
                egui::StrokeKind::Inside,
            );
            p.rect_stroke(
                egui::Rect::from_min_max(pt(5., 5.), pt(15., 15.)),
                1.,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        Icon::Eye => {
            path(&[
                (0., 8.),
                (4., 3.),
                (12., 3.),
                (16., 8.),
                (12., 13.),
                (4., 13.),
                (0., 8.),
            ]);
            p.circle_stroke(pt(8., 8.), 3. * size / 16., stroke);
        }
        Icon::Trash => {
            line((1., 3.), (15., 3.));
            path(&[(4., 3.), (5., 15.), (12., 15.), (13., 3.)]);
            line((6., 0.), (10., 0.));
        }
        Icon::Keepout => {
            p.rect_stroke(
                egui::Rect::from_min_max(pt(1., 1.), pt(15., 15.)),
                1.,
                stroke,
                egui::StrokeKind::Inside,
            );
            line((1., 1.), (15., 15.));
            line((15., 1.), (1., 15.));
        }
    }
}
