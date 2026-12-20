use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Stroke};
use std::f32::consts::{FRAC_PI_2, PI};

/// Draws the Upscale Compare brand mark matching `.brand-mark` in `src/styles.css`:
/// 19x19 rounded rect (`border: 1.5px solid #8d929c; border-radius: 3px`) with a centered
/// 2px vertical green accent bar extending 2.5px above and below the outer border.
pub fn draw_brand_mark(painter: &egui::Painter, rect: Rect, accent: Color32) {
    let border_color = Color32::from_rgb(0x8d, 0x92, 0x9c);
    painter.rect_stroke(
        rect,
        CornerRadius::same(3),
        Stroke::new(1.5_f32, border_color),
        egui::StrokeKind::Inside,
    );
    let cx = rect.center().x;
    painter.line_segment(
        [
            Pos2::new(cx, rect.top() - 2.5),
            Pos2::new(cx, rect.bottom() + 2.5),
        ],
        Stroke::new(2.0_f32, accent),
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    SplitScreen,
    SideBySide,
    ImagePlus,
    Upload,
    Download,
    FolderOpen,
    Swap,
    ChevronDown,
    Pencil,
    ChevronLeft,
    ChevronRight,
    Minus,
    Plus,
    Expand,
    Shrink,
    Info,
    Keyboard,
    Close,
    Github,
    Eye,
}

/// Draws an icon using the exact Lucide v0.468.0 24x24 SVG path geometry with
/// default Lucide stroke width (2.0 in 24x24 units) and rounded caps/joins.
pub fn draw_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    draw_icon_with_stroke(painter, rect, icon, color, 2.0);
}

/// Draws an icon using exact Lucide v0.468.0 24x24 SVG geometry and an explicit
/// Lucide `strokeWidth` (e.g. `1.6` for the landing hero Upload icon, `2.0` otherwise).
pub fn draw_icon_with_stroke(
    painter: &egui::Painter,
    rect: Rect,
    icon: Icon,
    color: Color32,
    lucide_stroke_width: f32,
) {
    let s = rect.width().min(rect.height());
    let origin = Pos2::new(rect.center().x - s * 0.5, rect.center().y - s * 0.5);
    let scale = s / 24.0;
    let sw = (lucide_stroke_width * scale).max(1.0);
    let stroke = Stroke::new(sw, color);
    let cap_r = sw * 0.5;

    let pt = |x: f32, y: f32| Pos2::new(origin.x + x * scale, origin.y + y * scale);

    // Draws an open polyline with round endcaps and round joins (matching Lucide SVG).
    let draw_open = |pts: &[Pos2]| {
        if pts.len() < 2 {
            return;
        }
        painter.line(pts.to_vec(), stroke);
        for &p in pts {
            painter.circle_filled(p, cap_r, color);
        }
    };

    // Draws a closed polyline loop.
    let draw_closed = |pts: &[Pos2]| {
        if pts.len() < 3 {
            return;
        }
        painter.add(egui::Shape::closed_line(pts.to_vec(), stroke));
    };

    // Draws a single line segment with round endcaps.
    let draw_seg = |a: Pos2, b: Pos2| {
        painter.line_segment([a, b], stroke);
        painter.circle_filled(a, cap_r, color);
        painter.circle_filled(b, cap_r, color);
    };

    // Draws a Lucide `h.01` dot (filled circle of diameter `stroke_width`).
    let draw_dot = |x: f32, y: f32| {
        painter.circle_filled(pt(x, y), cap_r.max(0.85), color);
    };

    match icon {
        // Lucide SquareSplitHorizontal (SplitSquareHorizontal):
        // M8 19H5c-1 0-2-1-2-2V7c0-1 1-2 2-2h3
        // M16 5h3c1 0 2 1 2 2v10c0 1-1 2-2 2h-3
        // line (12, 4) -> (12, 20)
        Icon::SplitScreen => {
            let mut left = Vec::with_capacity(20);
            left.push(pt(8.0, 19.0));
            left.push(pt(5.0, 19.0));
            push_arc(&mut left, pt, 5.0, 17.0, 2.0, FRAC_PI_2, PI, 6);
            left.push(pt(3.0, 7.0));
            push_arc(&mut left, pt, 5.0, 7.0, 2.0, PI, 1.5 * PI, 6);
            left.push(pt(8.0, 5.0));
            draw_open(&left);

            let mut right = Vec::with_capacity(20);
            right.push(pt(16.0, 5.0));
            right.push(pt(19.0, 5.0));
            push_arc(&mut right, pt, 19.0, 7.0, 2.0, -FRAC_PI_2, 0.0, 6);
            right.push(pt(21.0, 17.0));
            push_arc(&mut right, pt, 19.0, 17.0, 2.0, 0.0, FRAC_PI_2, 6);
            right.push(pt(16.0, 19.0));
            draw_open(&right);

            draw_seg(pt(12.0, 4.0), pt(12.0, 20.0));
        }

        // Lucide Columns2:
        // rect x=3 y=3 width=18 height=18 rx=2
        // M12 3v18
        Icon::SideBySide => {
            let r = Rect::from_min_max(pt(3.0, 3.0), pt(21.0, 21.0));
            painter.rect_stroke(
                r,
                CornerRadius::same((2.0 * scale).round().max(1.0) as u8),
                stroke,
                egui::StrokeKind::Middle,
            );
            draw_seg(pt(12.0, 3.0), pt(12.0, 21.0));
        }

        // Lucide ImagePlus:
        // M16 5h6
        // M19 2v6
        // M21 11.5V19a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h7.5
        // m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21
        // circle cx=9 cy=9 r=2
        Icon::ImagePlus => {
            // Plus sign at top-right
            draw_seg(pt(16.0, 5.0), pt(22.0, 5.0));
            draw_seg(pt(19.0, 2.0), pt(19.0, 8.0));

            // Open rounded picture frame
            let mut frame = Vec::with_capacity(28);
            frame.push(pt(21.0, 11.5));
            frame.push(pt(21.0, 19.0));
            push_arc(&mut frame, pt, 19.0, 19.0, 2.0, 0.0, FRAC_PI_2, 6);
            frame.push(pt(5.0, 21.0));
            push_arc(&mut frame, pt, 5.0, 19.0, 2.0, FRAC_PI_2, PI, 6);
            frame.push(pt(3.0, 5.0));
            push_arc(&mut frame, pt, 5.0, 5.0, 2.0, PI, 1.5 * PI, 6);
            frame.push(pt(12.5, 3.0));
            draw_open(&frame);

            // Mountain ridge with rounded peak (r=2 arc between (17.914,11.914) and (15.086,11.914),
            // circle center = (16.5, 13.328427), sweeping CCW from -45 deg to -135 deg)
            let mut ridge = Vec::with_capacity(12);
            ridge.push(pt(21.0, 15.0));
            push_arc(
                &mut ridge,
                pt,
                16.5,
                13.328_427,
                2.0,
                -PI * 0.25,
                -PI * 0.75,
                8,
            );
            ridge.push(pt(6.0, 21.0));
            draw_open(&ridge);

            // Sun circle
            painter.circle_stroke(pt(9.0, 9.0), 2.0 * scale, stroke);
        }

        // Lucide Upload:
        // M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4
        // polyline 17 8 12 3 7 8
        // line (12, 3) -> (12, 15)
        Icon::Upload => {
            let mut tray = Vec::with_capacity(20);
            tray.push(pt(21.0, 15.0));
            tray.push(pt(21.0, 19.0));
            push_arc(&mut tray, pt, 19.0, 19.0, 2.0, 0.0, FRAC_PI_2, 6);
            tray.push(pt(5.0, 21.0));
            push_arc(&mut tray, pt, 5.0, 19.0, 2.0, FRAC_PI_2, PI, 6);
            tray.push(pt(3.0, 15.0));
            draw_open(&tray);

            draw_open(&[pt(17.0, 8.0), pt(12.0, 3.0), pt(7.0, 8.0)]);
            draw_seg(pt(12.0, 3.0), pt(12.0, 15.0));
        }

        // Lucide Download:
        // M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4
        // polyline 7 10 12 15 17 10
        // line (12, 15) -> (12, 3)
        Icon::Download => {
            let mut tray = Vec::with_capacity(20);
            tray.push(pt(21.0, 15.0));
            tray.push(pt(21.0, 19.0));
            push_arc(&mut tray, pt, 19.0, 19.0, 2.0, 0.0, FRAC_PI_2, 6);
            tray.push(pt(5.0, 21.0));
            push_arc(&mut tray, pt, 5.0, 19.0, 2.0, FRAC_PI_2, PI, 6);
            tray.push(pt(3.0, 15.0));
            draw_open(&tray);

            draw_open(&[pt(7.0, 10.0), pt(12.0, 15.0), pt(17.0, 10.0)]);
            draw_seg(pt(12.0, 15.0), pt(12.0, 3.0));
        }

        // Lucide FolderOpen:
        // Back shell + open front flap on 24x24 grid
        Icon::FolderOpen => {
            let mut back = Vec::with_capacity(24);
            back.push(pt(2.0, 18.0));
            back.push(pt(2.0, 6.0));
            push_arc(&mut back, pt, 4.0, 6.0, 2.0, PI, 1.5 * PI, 5);
            back.push(pt(7.5, 4.0));
            back.push(pt(9.5, 6.5));
            back.push(pt(18.0, 6.5));
            push_arc(&mut back, pt, 18.0, 8.5, 2.0, -FRAC_PI_2, 0.0, 5);
            back.push(pt(20.0, 10.5));
            draw_open(&back);

            let mut flap = Vec::with_capacity(16);
            flap.push(pt(2.4, 19.0));
            flap.push(pt(5.0, 11.5));
            flap.push(pt(6.2, 10.5));
            flap.push(pt(20.8, 10.5));
            flap.push(pt(21.7, 11.5));
            flap.push(pt(19.5, 18.8));
            flap.push(pt(18.3, 20.0));
            flap.push(pt(4.0, 20.0));
            push_arc(&mut flap, pt, 4.0, 18.0, 2.0, FRAC_PI_2, PI, 5);
            draw_open(&flap);
        }

        // Lucide ArrowLeftRight:
        // M8 3 4 7l4 4
        // M4 7h16
        // m16 21 4-4-4-4
        // M20 17H4
        Icon::Swap => {
            draw_open(&[pt(8.0, 3.0), pt(4.0, 7.0), pt(8.0, 11.0)]);
            draw_seg(pt(4.0, 7.0), pt(20.0, 7.0));
            draw_open(&[pt(16.0, 21.0), pt(20.0, 17.0), pt(16.0, 13.0)]);
            draw_seg(pt(20.0, 17.0), pt(4.0, 17.0));
        }

        // Lucide ChevronDown: m6 9 6 6 6-6
        Icon::ChevronDown => {
            draw_open(&[pt(6.0, 9.0), pt(12.0, 15.0), pt(18.0, 9.0)]);
        }

        // Lucide Pencil:
        // M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352
        //   a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z
        // m15 5 4 4
        Icon::Pencil => {
            let mut body = Vec::with_capacity(24);
            // Rounded top-right cap centered at (19.181, 4.819) radius ~2.819, sweeping from +45° to -135°
            push_arc(
                &mut body,
                pt,
                19.181,
                4.819,
                2.819,
                PI * 0.25,
                -PI * 0.75,
                10,
            );
            // Diagonal down-left shaft to nib shoulder
            body.push(pt(3.842, 16.174));
            body.push(pt(3.342, 17.004));
            // Sharp-rounded nib tip
            body.push(pt(2.021, 21.356));
            body.push(pt(2.644, 21.978));
            // Lower shoulder back up-right
            body.push(pt(6.997, 20.658));
            body.push(pt(7.827, 20.161));
            draw_closed(&body);

            // Collar line across top of pencil body
            draw_seg(pt(15.0, 5.0), pt(19.0, 9.0));
        }

        // Lucide ChevronLeft: m15 18-6-6 6-6
        Icon::ChevronLeft => {
            draw_open(&[pt(15.0, 18.0), pt(9.0, 12.0), pt(15.0, 6.0)]);
        }

        // Lucide ChevronRight: m9 18 6-6-6-6
        Icon::ChevronRight => {
            draw_open(&[pt(9.0, 18.0), pt(15.0, 12.0), pt(9.0, 6.0)]);
        }

        // Lucide Minus: M5 12h14
        Icon::Minus => {
            draw_seg(pt(5.0, 12.0), pt(19.0, 12.0));
        }

        // Lucide Plus: M5 12h14, M12 5v14
        Icon::Plus => {
            draw_seg(pt(5.0, 12.0), pt(19.0, 12.0));
            draw_seg(pt(12.0, 5.0), pt(12.0, 19.0));
        }

        // Lucide Expand:
        // m21 21-6-6 m6 6v-4.8 m0 4.8h-4.8
        // M3 16.2V21 m0 0h4.8 M3 21l6-6
        // M21 7.8V3 m0 0h-4.8 M21 3l-6 6
        // M3 7.8V3 m0 0h4.8 M3 3l6 6
        Icon::Expand => {
            // Top-left outward arrow
            draw_seg(pt(9.0, 9.0), pt(3.0, 3.0));
            draw_open(&[pt(3.0, 7.8), pt(3.0, 3.0), pt(7.8, 3.0)]);
            // Top-right outward arrow
            draw_seg(pt(15.0, 9.0), pt(21.0, 3.0));
            draw_open(&[pt(16.2, 3.0), pt(21.0, 3.0), pt(21.0, 7.8)]);
            // Bottom-left outward arrow
            draw_seg(pt(9.0, 15.0), pt(3.0, 21.0));
            draw_open(&[pt(3.0, 16.2), pt(3.0, 21.0), pt(7.8, 21.0)]);
            // Bottom-right outward arrow
            draw_seg(pt(15.0, 15.0), pt(21.0, 21.0));
            draw_open(&[pt(21.0, 16.2), pt(21.0, 21.0), pt(16.2, 21.0)]);
        }

        // Lucide Shrink:
        // m15 15 6 6 m-6-6v4.8 m0-4.8h4.8
        // M9 19.8V15 m0 0H4.2 M9 15l-6 6
        // M15 4.2V9 m0 0h4.8 M15 9l6-6
        // M9 4.2V9 m0 0H4.2 M9 9 3 3
        Icon::Shrink => {
            // Top-left inward arrow
            draw_seg(pt(3.0, 3.0), pt(9.0, 9.0));
            draw_open(&[pt(9.0, 4.2), pt(9.0, 9.0), pt(4.2, 9.0)]);
            // Top-right inward arrow
            draw_seg(pt(21.0, 3.0), pt(15.0, 9.0));
            draw_open(&[pt(15.0, 4.2), pt(15.0, 9.0), pt(19.8, 9.0)]);
            // Bottom-left inward arrow
            draw_seg(pt(3.0, 21.0), pt(9.0, 15.0));
            draw_open(&[pt(9.0, 19.8), pt(9.0, 15.0), pt(4.2, 15.0)]);
            // Bottom-right inward arrow
            draw_seg(pt(21.0, 21.0), pt(15.0, 15.0));
            draw_open(&[pt(15.0, 19.8), pt(15.0, 15.0), pt(19.8, 15.0)]);
        }

        // Lucide Info:
        // circle cx=12 cy=12 r=10
        // M12 16v-4
        // M12 8h.01
        Icon::Info => {
            painter.circle_stroke(pt(12.0, 12.0), 10.0 * scale, stroke);
            draw_seg(pt(12.0, 16.0), pt(12.0, 12.0));
            draw_dot(12.0, 8.0);
        }

        // Lucide Keyboard:
        // rect x=2 y=4 width=20 height=16 rx=2
        // dots row 1 (y=8): x=6, 10, 14, 18
        // dots row 2 (y=12): x=8, 12, 16
        // spacebar: M7 16h10
        Icon::Keyboard => {
            let r = Rect::from_min_max(pt(2.0, 4.0), pt(22.0, 20.0));
            painter.rect_stroke(
                r,
                CornerRadius::same((2.0 * scale).round().max(1.0) as u8),
                stroke,
                egui::StrokeKind::Middle,
            );
            for &kx in &[6.0f32, 10.0, 14.0, 18.0] {
                draw_dot(kx, 8.0);
            }
            for &kx in &[8.0f32, 12.0, 16.0] {
                draw_dot(kx, 12.0);
            }
            draw_seg(pt(7.0, 16.0), pt(17.0, 16.0));
        }

        // Lucide X: M18 6 6 18, m6 6 12 12
        Icon::Close => {
            draw_seg(pt(18.0, 6.0), pt(6.0, 18.0));
            draw_seg(pt(6.0, 6.0), pt(18.0, 18.0));
        }

        // Lucide Github:
        // M15 22v-4a4.8 4.8 0 0 0-1-3.5c3 0 6-2 6-5.5.08-1.25-.27-2.48-1-3.5
        //   .28-1.15.28-2.35 0-3.5 0 0-1 0-3 1.5-2.64-.5-5.36-.5-8 0C6 2 5 2 5 2
        //   c-.3 1.15-.3 2.35 0 3.5A5.403 5.403 0 0 0 4 9c0 3.5 3 5.5 6 5.5
        //   -.39.49-.68 1.05-.85 1.65-.17.6-.22 1.23-.15 1.85v4
        // M9 18c-4.51 2-5-2-7-2
        Icon::Github => {
            let mut body = Vec::with_capacity(64);
            body.push(pt(15.0, 22.0));
            body.push(pt(15.0, 18.0));
            // Right neck curve (15,18) -> (14,14.5)
            push_cubic(
                &mut body,
                pt,
                (15.0, 18.0),
                (15.2, 16.4),
                (14.7, 15.3),
                (14.0, 14.5),
                5,
            );
            // Right cheek (14,14.5) -> (20,9)
            push_cubic(
                &mut body,
                pt,
                (14.0, 14.5),
                (17.0, 14.5),
                (20.0, 12.5),
                (20.0, 9.0),
                6,
            );
            // Right upper head (20,9) -> (19,5.5)
            push_cubic(
                &mut body,
                pt,
                (20.0, 9.0),
                (20.08, 7.75),
                (19.73, 6.52),
                (19.0, 5.5),
                4,
            );
            // Right ear (19,5.5) -> (19,2) -> (16,3.5)
            push_cubic(
                &mut body,
                pt,
                (19.0, 5.5),
                (19.28, 4.35),
                (19.28, 3.15),
                (19.0, 2.0),
                4,
            );
            push_cubic(
                &mut body,
                pt,
                (19.0, 2.0),
                (19.0, 2.0),
                (18.0, 2.0),
                (16.0, 3.5),
                4,
            );
            // Top of head (16,3.5) -> (8,3.5)
            push_cubic(
                &mut body,
                pt,
                (16.0, 3.5),
                (13.36, 3.0),
                (10.64, 3.0),
                (8.0, 3.5),
                5,
            );
            // Left ear (8,3.5) -> (5,2) -> (5,5.5)
            push_cubic(
                &mut body,
                pt,
                (8.0, 3.5),
                (6.0, 2.0),
                (5.0, 2.0),
                (5.0, 2.0),
                4,
            );
            push_cubic(
                &mut body,
                pt,
                (5.0, 2.0),
                (4.7, 3.15),
                (4.7, 4.35),
                (5.0, 5.5),
                4,
            );
            // Left upper head (5,5.5) -> (4,9)
            push_cubic(
                &mut body,
                pt,
                (5.0, 5.5),
                (4.27, 6.52),
                (3.92, 7.75),
                (4.0, 9.0),
                4,
            );
            // Left cheek (4,9) -> (10,14.5)
            push_cubic(
                &mut body,
                pt,
                (4.0, 9.0),
                (4.0, 12.5),
                (7.0, 14.5),
                (10.0, 14.5),
                6,
            );
            // Left neck (10,14.5) -> (9.15,16.15) -> (9,18) -> (9,22)
            push_cubic(
                &mut body,
                pt,
                (10.0, 14.5),
                (9.61, 14.99),
                (9.32, 15.55),
                (9.15, 16.15),
                4,
            );
            push_cubic(
                &mut body,
                pt,
                (9.15, 16.15),
                (8.98, 16.75),
                (8.93, 17.38),
                (9.0, 18.0),
                4,
            );
            body.push(pt(9.0, 22.0));
            draw_open(&body);

            // Tail: M9 18c-4.51 2-5-2-7-2
            let mut tail = Vec::with_capacity(10);
            tail.push(pt(9.0, 18.0));
            push_cubic(
                &mut tail,
                pt,
                (9.0, 18.0),
                (4.49, 20.0),
                (4.0, 16.0),
                (2.0, 16.0),
                8,
            );
            draw_open(&tail);
        }
        Icon::Eye => {
            // Lucide `eye`: symmetric upper and lower curves + center pupil circle (r=3 at 12,12)
            let mut top = Vec::with_capacity(14);
            top.push(pt(2.0, 12.0));
            push_cubic(
                &mut top,
                pt,
                (2.0, 12.0),
                (5.5, 5.2),
                (18.5, 5.2),
                (22.0, 12.0),
                12,
            );
            draw_open(&top);

            let mut bottom = Vec::with_capacity(14);
            bottom.push(pt(2.0, 12.0));
            push_cubic(
                &mut bottom,
                pt,
                (2.0, 12.0),
                (5.5, 18.8),
                (18.5, 18.8),
                (22.0, 12.0),
                12,
            );
            draw_open(&bottom);

            painter.circle_stroke(pt(12.0, 12.0), 3.0 * scale, stroke);
        }
    }
}

fn push_arc(
    out: &mut Vec<Pos2>,
    pt: impl Fn(f32, f32) -> Pos2,
    cx: f32,
    cy: f32,
    r: f32,
    start_rad: f32,
    end_rad: f32,
    steps: usize,
) {
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = start_rad + (end_rad - start_rad) * t;
        out.push(pt(cx + r * a.cos(), cy + r * a.sin()));
    }
}

fn push_cubic(
    out: &mut Vec<Pos2>,
    pt: impl Fn(f32, f32) -> Pos2,
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
    p3: (f32, f32),
    steps: usize,
) {
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let u = 1.0 - t;
        let uu = u * u;
        let tt = t * t;
        let x = uu * u * p0.0 + 3.0 * uu * t * p1.0 + 3.0 * u * tt * p2.0 + tt * t * p3.0;
        let y = uu * u * p0.1 + 3.0 * uu * t * p1.1 + 3.0 * u * tt * p2.1 + tt * t * p3.1;
        out.push(pt(x, y));
    }
}
