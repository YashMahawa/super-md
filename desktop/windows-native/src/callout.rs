use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

pub fn icon(kind: &str) -> &'static str {
    match kind {
        "tip" | "hint" => include_str!("../../../public/icons/CalloutTip.svg"),
        "warning" | "caution" => include_str!("../../../public/icons/CalloutWarning.svg"),
        "error" | "danger" => include_str!("../../../public/icons/CalloutError.svg"),
        "success" => include_str!("../../../public/icons/CalloutSuccess.svg"),
        "question" | "faq" => include_str!("../../../public/icons/CalloutQuestion.svg"),
        "answer" | "solution" => include_str!("../../../public/icons/CalloutAnswer.svg"),
        "example" => include_str!("../../../public/icons/CalloutExample.svg"),
        "quote" => include_str!("../../../public/icons/CalloutQuote.svg"),
        _ => include_str!("../../../public/icons/CalloutInfo.svg"),
    }
}

pub fn accent(kind: &str, light: bool, fallback: D2D1_COLOR_F) -> D2D1_COLOR_F {
    let (dark, light_hex) = match kind {
        "tip" | "success" | "check" => (0x39aa7a, 0x1b6948),
        "warning" | "caution" => (0xd49a3d, 0x7d520d),
        "error" | "danger" | "failure" => (0xdf6f72, 0xa52b30),
        "info" | "question" => (0x65a7e6, 0x245d92),
        "example" | "abstract" | "summary" => (0xad8be3, 0x6b3998),
        _ => return fallback,
    };
    let rgb = if light { light_hex } else { dark } as u32;
    D2D1_COLOR_F {
        r: (rgb >> 16) as f32 / 255.0,
        g: ((rgb >> 8) & 255) as f32 / 255.0,
        b: (rgb & 255) as f32 / 255.0,
        a: 1.0,
    }
}
