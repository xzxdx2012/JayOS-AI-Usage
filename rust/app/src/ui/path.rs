use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::core::*;

use super::draw::v2;

pub fn geometry(factory: &ID2D1Factory1, data: &str) -> Result<ID2D1PathGeometry> {
    unsafe {
        let geo = factory.CreatePathGeometry()?;
        let sink = geo.Open()?;
        let mut cur = (0.0, 0.0);
        let mut open = false;
        for (cmd, args) in commands(data) {
            if matches!(cmd, 'M' | 'Z') && open {
                sink.EndFigure(if cmd == 'Z' { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
                open = false;
            }
            match (cmd, &args[..]) {
                ('M', &[x, y]) => {
                    sink.BeginFigure(v2(x, y), D2D1_FIGURE_BEGIN_FILLED);
                    open = true;
                    cur = (x, y);
                }
                ('L', &[x, y]) => cur = (x, y),
                ('H', &[x]) => cur.0 = x,
                ('V', &[y]) => cur.1 = y,
                ('Q', &[x1, y1, x, y]) => {
                    sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: v2(x1, y1), point2: v2(x, y) });
                    cur = (x, y);
                }
                ('C', &[x1, y1, x2, y2, x, y]) => {
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v2(x1, y1), point2: v2(x2, y2), point3: v2(x, y) });
                    cur = (x, y);
                }
                ('A', &[rx, ry, rot, large, sweep, x, y]) => {
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: v2(x, y),
                        size: D2D_SIZE_F { width: rx, height: ry },
                        rotationAngle: rot,
                        sweepDirection: if sweep != 0.0 { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                        arcSize: if large != 0.0 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                    });
                    cur = (x, y);
                }
                _ => {}
            }
            if matches!(cmd, 'L' | 'H' | 'V') {
                sink.AddLine(v2(cur.0, cur.1));
            }
        }
        if open {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        sink.Close()?;
        geo.cast()
    }
}

fn commands(data: &str) -> Vec<(char, Vec<f32>)> {
    let mut out: Vec<(char, Vec<f32>)> = Vec::new();
    for word in data.split([' ', ',']) {
        let number = word.trim_start_matches(|c: char| c.is_ascii_alphabetic());
        if let Some(cmd) = word.chars().next().filter(char::is_ascii_alphabetic) {
            out.push((cmd, Vec::new()));
        }
        if let (Ok(v), Some((_, args))) = (number.parse(), out.last_mut()) {
            args.push(v);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_xaml_icon_data() {
        let c = commands("M8,1.75 A6.25,6.25 0 1 1 7.99,1.75 Z M8,4.6 V8 L10.4,-9.4");
        assert_eq!(c.iter().map(|x| x.0).collect::<String>(), "MAZMVL");
        assert_eq!(c[0].1, [8.0, 1.75]);
        assert_eq!(c[1].1, [6.25, 6.25, 0.0, 1.0, 1.0, 7.99, 1.75]);
        assert!(c[2].1.is_empty());
        assert_eq!(c[5].1, [10.4, -9.4]);
    }
}
