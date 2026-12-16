//! 호스트 셸, 컨테이너 로그, 로컬 터미널이 같은 바탕색과 글자색을 사용한다.
use crate::Session;
use gpui::{App, Window, WindowAppearance};
use kerminal_terminal::{TerminalPalette, TerminalRgb};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Theme {
    // 기본 대시보드는 macOS의 외관 설정과 관계없이 밝은 배경을 사용한다.
    #[default]
    Light,
    Dark,
    System,
}

pub struct Palette {
    pub dark: bool,
    pub surface: u32,
    pub panel: u32,
    pub bar: u32,
    pub rule: u32,
    pub button: u32,
    pub hover: u32,
    pub tint: u32,
    pub text: u32,
    pub output: u32,
    pub muted: u32,
    pub accent: u32,
    pub success: u32,
    pub warning: u32,
    pub danger: u32,
    pub cursor: u32,
    pub selection: u32,
}

pub const LIGHT: Palette = Palette {
    dark: false,
    surface: 0xffffff,
    panel: 0xffffff,
    bar: 0xf5f7fb,
    rule: 0xdfe5ed,
    button: 0xeff2f7,
    hover: 0xe1e9f5,
    tint: 0xe5edff,
    text: 0x162235,
    output: 0x243248,
    muted: 0x55657c,
    accent: 0x2359cf,
    success: 0x097354,
    warning: 0x99520a,
    danger: 0xb62b3c,
    cursor: 0x3267de,
    selection: 0x82afff,
};

const DARK: Palette = Palette {
    dark: true,
    surface: 0x11141a,
    panel: 0x15191f,
    bar: 0x1c2027,
    rule: 0x303640,
    button: 0x232b36,
    hover: 0x33425a,
    tint: 0x253851,
    text: 0xf1f4fa,
    output: 0xdbe2ee,
    muted: 0xa5b1c3,
    accent: 0x92bfff,
    success: 0x85dcb5,
    warning: 0xffc38c,
    danger: 0xf49a9e,
    cursor: 0x9ccaff,
    selection: 0x77adff,
};

pub fn colors(window: &Window, cx: &App) -> &'static Palette {
    let dark = match cx.global::<Session>().terminal_theme {
        Theme::Light => false,
        Theme::Dark => true,
        Theme::System => matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    };
    if dark { &DARK } else { &LIGHT }
}

impl Palette {
    pub fn terminal(&self, log: bool) -> TerminalPalette {
        fn color(value: u32) -> TerminalRgb {
            let [_, r, g, b] = value.to_be_bytes();
            TerminalRgb::new(r, g, b)
        }
        let foreground = color(self.output);
        let background = color(if log { self.panel } else { self.surface });
        let cursor = color(self.cursor);
        if self.dark {
            return TerminalPalette::with_defaults(foreground, background, cursor);
        }
        // 기본 ANSI의 밝은 녹색·노란색 프롬프트는 흰 바탕에서 읽기 어렵다.
        let ansi = [
            0x172234, 0xb1263b, 0x096944, 0x885400, 0x214ebe, 0x88349b, 0x086a80, 0x58667c,
            0x657187, 0xd1273e, 0x008255, 0x9d6100, 0x265ee2, 0xa32eb5, 0x007b93, 0x39485e,
        ];
        let mut palette =
            TerminalPalette::from_ansi(foreground, background, cursor, ansi.map(color));
        palette.bright_foreground = color(self.text);
        palette.dim_foreground = color(self.muted);
        palette
    }
}
