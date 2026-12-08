use windows::Win32::{
    Foundation::RECT as DrawRect,
    Graphics::{
        Direct2D::{Common::*, *},
        Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        Gdi::HDC as DrawDc,
    },
};
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::HDC};

pub struct Canvas {
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
}

impl Canvas {
    pub unsafe fn new() -> windows::core::Result<Self> {
        let factory = D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            ..Default::default()
        })?;
        let brush = target.CreateSolidColorBrush(&color(0), None)?;
        Ok(Self { target, brush })
    }

    pub unsafe fn paint(
        &self,
        hdc: HDC,
        rect: RECT,
        background: u32,
        draw: impl FnOnce(&Self),
    ) -> windows::core::Result<()> {
        self.target.BindDC(
            DrawDc(hdc),
            &DrawRect {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            },
        )?;
        self.target.SetDpi(96.0, 96.0);
        self.target
            .SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        self.target.BeginDraw();
        self.target.Clear(Some(&color(background)));
        draw(self);
        self.target.EndDraw(None, None)
    }

    pub unsafe fn pill(&self, rect: RECT, fill: u32, outline: Option<u32>) {
        let radius = (rect.bottom - rect.top).min(rect.right - rect.left).max(0) as f32 * 0.5;
        self.rounded(rect, radius, fill, outline);
    }

    pub unsafe fn rounded(&self, rect: RECT, radius: f32, fill: u32, outline: Option<u32>) {
        let rounded = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: rect.left as f32,
                top: rect.top as f32,
                right: rect.right as f32,
                bottom: rect.bottom as f32,
            },
            radiusX: radius,
            radiusY: radius,
        };
        self.brush.SetColor(&color(fill));
        self.target.FillRoundedRectangle(&rounded, &self.brush);
        if let Some(ink) = outline {
            self.brush.SetColor(&color(ink));
            self.target
                .DrawRoundedRectangle(&rounded, &self.brush, 1.0, None::<&ID2D1StrokeStyle>);
        }
    }
}

fn color(rgb: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (rgb & 255) as f32 / 255.0,
        g: ((rgb >> 8) & 255) as f32 / 255.0,
        b: ((rgb >> 16) & 255) as f32 / 255.0,
        a: 1.0,
    }
}
