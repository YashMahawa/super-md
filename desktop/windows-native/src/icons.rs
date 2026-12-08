use resvg::{tiny_skia, usvg};
use windows::Win32::{
    Foundation::RECT,
    Graphics::{
        Direct2D::{Common::*, *},
        Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        Gdi::HDC,
    },
};
use windows_numerics::{Matrix3x2, Vector2};

#[derive(Clone, Copy)]
pub enum Icon {
    OpenFolder,
    OpenNote,
    Save,
    Settings,
    Export,
    Fullscreen,
}

impl Icon {
    // The same asset paths that linux-gtk/src/icons.gresource.xml resolves.
    fn svg(self) -> &'static str {
        match self {
            Self::OpenFolder => include_str!("../../icons/FolderOpen.svg"),
            Self::OpenNote => include_str!("../../icons/File.svg"),
            Self::Save => include_str!("../../icons/FloppyDisk.svg"),
            Self::Settings => include_str!("../../icons/GearSix.svg"),
            Self::Export => include_str!("../../icons/Export.svg"),
            Self::Fullscreen => include_str!("../../icons/Fullscreen.svg"),
        }
    }
}

pub struct Icons {
    factory: ID2D1Factory,
    target: ID2D1DCRenderTarget,
    geometry: [Option<ID2D1PathGeometry>; 6],
}

impl Icons {
    pub fn new() -> Option<Self> {
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }.ok()?;
        let properties = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        let target = unsafe { factory.CreateDCRenderTarget(&properties) }.ok()?;
        Some(Self {
            factory,
            target,
            geometry: Default::default(),
        })
    }

    pub unsafe fn draw(
        &mut self,
        icon: Icon,
        hdc: windows_sys::Win32::Graphics::Gdi::HDC,
        left: i32,
        top: i32,
        size: i32,
        ink: u32,
        background: u32,
    ) -> Option<()> {
        let slot = &mut self.geometry[icon as usize];
        if slot.is_none() {
            *slot = Some(load_geometry(&self.factory, icon.svg())?);
        }
        let geometry = slot.as_ref()?;
        let rect = RECT {
            left,
            top,
            right: left + size,
            bottom: top + size,
        };
        self.target.BindDC(HDC(hdc), &rect).ok()?;
        let brush = self.target.CreateSolidColorBrush(&color(ink), None).ok()?;
        let scale = size as f32 / 24.0;
        self.target
            .SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        self.target.BeginDraw();
        self.target.Clear(Some(&color(background)));
        self.target.SetTransform(&Matrix3x2 {
            M11: scale,
            M22: scale,
            ..Default::default()
        });
        self.target
            .FillGeometry(geometry, &brush, None::<&ID2D1Brush>);
        self.target.EndDraw(None, None).ok()
    }
}

fn color(value: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (value & 0xff) as f32 / 255.0,
        g: ((value >> 8) & 0xff) as f32 / 255.0,
        b: ((value >> 16) & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

/// GTK's selected toolbar assets are single filled paths. Let the SVG parser
/// resolve the viewBox and path commands, then send the original curves to
/// Direct2D so the glyph stays sharp at each monitor's DPI.
fn load_geometry(factory: &ID2D1Factory, svg: &str) -> Option<ID2D1PathGeometry> {
    use tiny_skia::PathSegment;

    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).ok()?;
    let mut group = tree.root();
    while let [usvg::Node::Group(child)] = group.children() {
        group = child;
    }
    let [usvg::Node::Path(path)] = group.children() else {
        return None;
    };
    let rule = match path.fill()?.rule() {
        usvg::FillRule::NonZero => D2D1_FILL_MODE_WINDING,
        usvg::FillRule::EvenOdd => D2D1_FILL_MODE_ALTERNATE,
    };
    let path_data = path.data().clone().transform(path.abs_transform())?;
    let geometry = unsafe { factory.CreatePathGeometry() }.ok()?;
    let sink = unsafe { geometry.Open() }.ok()?;
    let point = |p: tiny_skia::Point| Vector2 { X: p.x, Y: p.y };
    let mut open = false;
    unsafe {
        sink.SetFillMode(rule);
        for segment in path_data.segments() {
            match segment {
                PathSegment::MoveTo(p) => {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    sink.BeginFigure(point(p), D2D1_FIGURE_BEGIN_FILLED);
                    open = true;
                }
                PathSegment::LineTo(p) => sink.AddLine(point(p)),
                PathSegment::QuadTo(p1, p2) => {
                    sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                        point1: point(p1),
                        point2: point(p2),
                    });
                }
                PathSegment::CubicTo(p1, p2, p3) => {
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: point(p1),
                        point2: point(p2),
                        point3: point(p3),
                    });
                }
                PathSegment::Close => {
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    open = false;
                }
            }
        }
        if open {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        sink.Close().ok()?;
    }
    Some(geometry)
}
