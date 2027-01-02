// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-01c47761c360164d

//! Consistent vector icon set drawn directly on the egui painter. No
//! Unicode glyph icons are used anywhere in the dashboard.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Recalibrate,
    Reset,
    Terminal,
    Rescue,
    ChevronDown,
    Copy,
    Check,
    Alert,
    Motion,
    MotionOff,
    ArrowUp,
    Lock,
    Unlock,
}

/// Paint an icon inside `rect` at its natural orientation.
pub fn paint(p: &Painter, rect: Rect, icon: Icon, color: Color32, width: f32) {
    paint_rotated(p, rect, icon, color, width, 0.0);
}

/// Paint an icon with a rotation around the centre of `rect`.
pub fn paint_rotated(p: &Painter, rect: Rect, icon: Icon, color: Color32, width: f32, angle: f32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.5 * 0.86;
    let pt = |x: f32, y: f32| -> Pos2 {
        let (sn, cs) = angle.sin_cos();
        c + Vec2::new(x * cs - y * sn, x * sn + y * cs) * s
    };
    let stroke = Stroke::new(width, color);
    let line = |a: (f32, f32), b: (f32, f32)| {
        p.line_segment([pt(a.0, a.1), pt(b.0, b.1)], stroke);
    };
    let poly = |pts: &[(f32, f32)], close: bool| {
        let mut v: Vec<Pos2> = pts.iter().map(|&(x, y)| pt(x, y)).collect();
        if close {
            if let Some(&first) = v.first() {
                v.push(first);
            }
        }
        p.add(Shape::line(v, stroke));
    };
    let arc = |cx: f32, cy: f32, r: f32, a0: f32, a1: f32, steps: usize| -> Vec<(f32, f32)> {
        (0..=steps)
            .map(|i| {
                let a = a0 + (a1 - a0) * i as f32 / steps as f32;
                (cx + r * a.cos(), cy + r * a.sin())
            })
            .collect()
    };

    match icon {
        Icon::Lock | Icon::Unlock => {
            let x = if matches!(icon, Icon::Lock) {
                0.0
            } else {
                0.16
            };
            p.rect_stroke(
                Rect::from_min_max(pt(-0.65, -0.05), pt(0.65, 0.87)),
                s * 0.16,
                stroke,
            );
            line((-0.41 + x, -0.06), (-0.41 + x, -0.4));
            poly(
                &arc(
                    x,
                    -0.4,
                    0.41,
                    std::f32::consts::PI,
                    std::f32::consts::TAU,
                    16,
                ),
                false,
            );
            if matches!(icon, Icon::Lock) {
                line((0.41, -0.4), (0.41, -0.06));
            }
            line((0.0, 0.31), (0.0, 0.5));
        }
        Icon::Recalibrate => {
            // Crosshair target: ring + cardinal ticks + centre dot.
            poly(&arc(0.0, 0.0, 0.56, 0.0, std::f32::consts::TAU, 32), true);
            line((0.0, -0.94), (0.0, -0.72));
            line((0.0, 0.72), (0.0, 0.94));
            line((-0.94, 0.0), (-0.72, 0.0));
            line((0.72, 0.0), (0.94, 0.0));
            p.circle_filled(pt(0.0, 0.0), (s * 0.16).max(1.1), color);
        }
        Icon::Reset => {
            // Open circular arrow, counter-clockwise.
            let pts = arc(0.0, 0.0, 0.62, -0.95, -5.75, 30);
            poly(&pts, false);
            let (ex, ey) = pts[0];
            line((ex, ey), (ex + 0.30, ey - 0.12));
            line((ex, ey), (ex - 0.06, ey + 0.32));
        }
        Icon::Terminal => {
            let outer = Rect::from_center_size(c, Vec2::new(s * 1.74, s * 1.36));
            p.rect_stroke(outer, s * 0.22, stroke);
            poly(&[(-0.42, -0.22), (-0.12, 0.06), (-0.42, 0.34)], false);
            line((0.0, 0.34), (0.42, 0.34));
        }
        Icon::Rescue => {
            // Shield with a medical-style plus for the dead-sensor fallback.
            poly(
                &[
                    (0.0, -0.86),
                    (0.68, -0.58),
                    (0.64, 0.10),
                    (0.36, 0.58),
                    (0.0, 0.84),
                    (-0.36, 0.58),
                    (-0.64, 0.10),
                    (-0.68, -0.58),
                ],
                true,
            );
            line((0.0, -0.30), (0.0, 0.30));
            line((-0.30, 0.0), (0.30, 0.0));
        }
        Icon::ChevronDown => {
            poly(&[(-0.52, -0.22), (0.0, 0.30), (0.52, -0.22)], false);
        }
        Icon::Copy => {
            let back =
                Rect::from_center_size(c + Vec2::new(0.16, -0.16) * s, Vec2::splat(s * 1.02));
            let front =
                Rect::from_center_size(c + Vec2::new(-0.14, 0.14) * s, Vec2::splat(s * 1.02));
            p.rect_stroke(back, s * 0.18, stroke);
            p.rect_stroke(front, s * 0.18, stroke);
        }
        Icon::Check => {
            poly(&[(-0.62, 0.02), (-0.18, 0.46), (0.64, -0.42)], false);
        }
        Icon::Alert => {
            poly(&[(0.0, -0.78), (0.80, 0.64), (-0.80, 0.64)], true);
            line((0.0, -0.22), (0.0, 0.22));
            p.circle_filled(pt(0.0, 0.44), (s * 0.09).max(1.0), color);
        }
        Icon::Motion => {
            // Two calm waves.
            for (base, phase) in [(-0.28f32, 0.0f32), (0.28, 0.35)] {
                let pts: Vec<(f32, f32)> = (0..=24)
                    .map(|i| {
                        let x = -0.82 + 1.64 * i as f32 / 24.0;
                        (x, base + 0.16 * (x * 5.2 + phase).sin())
                    })
                    .collect();
                poly(&pts, false);
            }
        }
        Icon::MotionOff => {
            for (base, phase) in [(-0.28f32, 0.0f32), (0.28, 0.35)] {
                let pts: Vec<(f32, f32)> = (0..=24)
                    .map(|i| {
                        let x = -0.82 + 1.64 * i as f32 / 24.0;
                        (x, base + 0.16 * (x * 5.2 + phase).sin())
                    })
                    .collect();
                poly(&pts, false);
            }
            line((-0.76, 0.78), (0.76, -0.78));
        }
        Icon::ArrowUp => {
            let tri = vec![pt(0.0, -0.62), pt(0.56, 0.38), pt(-0.56, 0.38)];
            p.add(Shape::convex_polygon(tri, color, Stroke::NONE));
        }
    }
}
