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
    ExitFullscreen,
    Sidebar,
    Undo,
    Redo,
    Find,
    Agents,
    Share,
    More,
    Lock,
    Unlock,
    Close,
    FindPrevious,
    FindNext,
    MatchCase,
    WholeWord,
    Regex,
    Add,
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
            Self::ExitFullscreen => include_str!("../../icons/FullscreenExit.svg"),
            Self::Sidebar => include_str!("../../icons/SidebarSimple.svg"),
            Self::Undo => include_str!("../../icons/Undo.svg"),
            Self::Redo => include_str!("../../icons/Redo.svg"),
            Self::Find => include_str!("../../icons/MagnifyingGlass.svg"),
            Self::Agents => include_str!("../../icons/Bug.svg"),
            Self::Share => include_str!("../../icons/ShareNetwork.svg"),
            Self::More => include_str!("../../icons/More.svg"),
            Self::Lock => include_str!("../../icons/Lock.svg"),
            Self::Unlock => include_str!("../../icons/LockOpen.svg"),
            Self::Close => include_str!("../../icons/X.svg"),
            Self::FindPrevious => include_str!("../../icons/FindPrevious.svg"),
            Self::FindNext => include_str!("../../icons/FindNext.svg"),
            Self::MatchCase => include_str!("../../icons/MatchCase.svg"),
            Self::WholeWord => include_str!("../../icons/WholeWord.svg"),
            Self::Regex => include_str!("../../icons/Regex.svg"),
            Self::Add => include_str!("../../icons/Plus.svg"),
        }
    }
}

pub struct Icons {
    factory: ID2D1Factory,
    target: ID2D1DCRenderTarget,
    geometry: [Option<Vec<ID2D1PathGeometry>>; Icon::Add as usize + 1],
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
            *slot = Some(load_geometries(&self.factory, icon.svg())?);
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
        for path in geometry {
            self.target.FillGeometry(path, &brush, None::<&ID2D1Brush>);
        }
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

/// Resolve the shared SVG's path, shape and stroke commands at their
/// original coordinates and pass their vector outlines to Direct2D.
pub(crate) fn load_geometries(factory: &ID2D1Factory, svg: &str) -> Option<Vec<ID2D1PathGeometry>> {
    fn collect(
        factory: &ID2D1Factory,
        group: &usvg::Group,
        out: &mut Vec<ID2D1PathGeometry>,
    ) -> Option<()> {
        for node in group.children() {
            match node {
                usvg::Node::Group(group) => collect(factory, group, out)?,
                usvg::Node::Path(path) if path.is_visible() => {
                    if let Some(fill) = path.fill() {
                        let rule = match fill.rule() {
                            usvg::FillRule::NonZero => D2D1_FILL_MODE_WINDING,
                            usvg::FillRule::EvenOdd => D2D1_FILL_MODE_ALTERNATE,
                        };
                        let shape = path.data().clone().transform(path.abs_transform())?;
                        out.push(load_path(factory, &shape, rule)?);
                    }
                    if let Some(stroke) = path.stroke() {
                        let outline = path
                            .data()
                            .stroke(&stroke.to_tiny_skia(), 1.0)?
                            .transform(path.abs_transform())?;
                        out.push(load_path(factory, &outline, D2D1_FILL_MODE_WINDING)?);
                    }
                }
                _ => {}
            }
        }
        Some(())
    }
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).ok()?;
    let mut out = Vec::new();
    collect(factory, tree.root(), &mut out)?;
    Some(out)
}

fn load_path(
    factory: &ID2D1Factory,
    path_data: &tiny_skia::Path,
    rule: D2D1_FILL_MODE,
) -> Option<ID2D1PathGeometry> {
    use tiny_skia::PathSegment;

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
