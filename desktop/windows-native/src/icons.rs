use resvg::{tiny_skia, usvg};
use windows::Win32::Graphics::Direct2D::{Common::*, *};
use windows_numerics::Vector2;
use windows_sys::Win32::Graphics::Gdi::{
    StretchDIBits, BITMAPINFO, BI_RGB, DIB_RGB_COLORS, HDC, SRCCOPY,
};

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
    FindReplace,
    WholeWord,
    Regex,
    Minimize,
    Maximize,
    Restore,
    Copy,
    Image,
    Code,
    Formula,
    Table,
    Words,
    SelectAll,
    Palette,
    Book,
    Language,
    Accessibility,
    Download,
    Storage,
    Robot,
    Keyboard,
    Info,
    Caret,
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
            Self::FindReplace => include_str!("../../icons/FindReplace.svg"),
            Self::WholeWord => include_str!("../../icons/WholeWord.svg"),
            Self::Regex => include_str!("../../icons/Regex.svg"),
            Self::Minimize => include_str!("../../icons/Minimize.svg"),
            Self::Maximize => include_str!("../../icons/Maximize.svg"),
            Self::Restore => include_str!("../../icons/Restore.svg"),
            Self::Copy => include_str!("../../icons/ContentCopy.svg"),
            Self::Image => include_str!("../../icons/Image.svg"),
            Self::Code => include_str!("../../icons/Code.svg"),
            Self::Formula => include_str!("../../icons/MathOperations.svg"),
            Self::Table => include_str!("../../icons/Contents.svg"),
            Self::Words => include_str!("../../icons/EditNote.svg"),
            Self::SelectAll => include_str!("../../icons/Check.svg"),
            Self::Palette => include_str!("../../icons/Palette.svg"),
            Self::Book => include_str!("../../icons/MenuBook.svg"),
            Self::Language => include_str!("../../icons/Translate.svg"),
            Self::Accessibility => include_str!("../../icons/Accessibility.svg"),
            Self::Download => include_str!("../../icons/DownloadSimple.svg"),
            Self::Storage => include_str!("../../icons/HardDrive.svg"),
            Self::Robot => include_str!("../../icons/SmartToy.svg"),
            Self::Keyboard => include_str!("../../icons/Keyboard.svg"),
            Self::Info => include_str!("../../icons/Info.svg"),
            Self::Caret => include_str!("../../icons/CaretDown.svg"),
            Self::Add => include_str!("../../icons/Plus.svg"),
        }
    }
}

pub struct Icons {
    glyphs: [Option<Glyph>; Icon::Add as usize + 1],
}

impl Default for Icons {
    fn default() -> Self {
        Self {
            glyphs: std::array::from_fn(|_| None),
        }
    }
}

struct Glyph {
    size: i32,
    mask: Vec<u8>,
    colors: (u32, u32),
    pixels: Vec<u8>,
}

impl Glyph {
    fn rasterize(icon: Icon, size: i32) -> Option<Self> {
        let tree = usvg::Tree::from_str(icon.svg(), &usvg::Options::default()).ok()?;
        let mut bitmap = tiny_skia::Pixmap::new(size.try_into().ok()?, size.try_into().ok()?)?;
        let scale = size as f32 / 24.0;
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut bitmap.as_mut(),
        );
        let mask: Vec<u8> = bitmap.pixels().iter().map(|pixel| pixel.alpha()).collect();
        Some(Self {
            size,
            pixels: vec![0; mask.len() * 4],
            mask,
            colors: (0, 0),
        })
    }

    fn composite(&mut self, ink: u32, background: u32) {
        if self.colors == (ink, background) {
            return;
        }
        self.colors = (ink, background);
        for (&coverage, pixel) in self.mask.iter().zip(self.pixels.chunks_exact_mut(4)) {
            let coverage = u32::from(coverage);
            let channel = |shift: usize| {
                let ink = (ink >> shift) & 255;
                let background = (background >> shift) & 255;
                ((ink * coverage + background * (255 - coverage) + 127) / 255) as u8
            };
            pixel.copy_from_slice(&[channel(16), channel(8), channel(0), 255]);
        }
    }
}

impl Icons {
    pub unsafe fn draw(
        &mut self,
        icon: Icon,
        hdc: HDC,
        left: i32,
        top: i32,
        size: i32,
        ink: u32,
        background: u32,
    ) -> Option<()> {
        let slot = &mut self.glyphs[icon as usize];
        if slot.as_ref().is_none_or(|glyph| glyph.size != size) {
            *slot = Glyph::rasterize(icon, size);
        }
        let glyph = slot.as_mut()?;
        glyph.composite(ink, background);
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = std::mem::size_of_val(&info.bmiHeader) as u32;
        info.bmiHeader.biWidth = size;
        info.bmiHeader.biHeight = -size;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let rows = StretchDIBits(
            hdc,
            left,
            top,
            size,
            size,
            0,
            0,
            size,
            size,
            glyph.pixels.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        (rows != 0 && rows != -1).then_some(())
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
