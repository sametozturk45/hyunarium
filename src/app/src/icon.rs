//! Line symbols of the interface, drawn on a 24 x 24 grid.

use iced::Theme;
use iced::widget::{Svg, svg};

use crate::theme::{self, Tint};

macro_rules! symbols {
    ($($name:ident => $shapes:literal),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Icon { $($name),+ }

        impl Icon {
            fn source(self) -> &'static [u8] {
                match self {
                    $(Self::$name => concat!(
                        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"#,
                        $shapes,
                        "</svg>"
                    ).as_bytes()),+
                }
            }
        }
    };
}

symbols! {
    Dashboard => r#"<rect x="3" y="3" width="7" height="9" rx="1.5"/><rect x="14" y="3" width="7" height="5" rx="1.5"/><rect x="14" y="12" width="7" height="9" rx="1.5"/><rect x="3" y="16" width="7" height="5" rx="1.5"/>"#,
    Activity => r#"<path d="M22 12h-4l-3 9L9 3l-3 9H2"/>"#,
    Gauge => r#"<path d="M12 14l4-4"/><path d="M3.340 19a10 10 0 1 1 17.320 0"/>"#,
    Wine => r#"<path d="M8 22h8M12 15v7M7 3h10l.8 5.500a5.800 5.800 0 0 1-11.600 0L7 3zM6.500 9h11"/>"#,
    Gear => r#"<circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.930 4.930l2.120 2.120M16.950 16.950l2.120 2.120M4.930 19.070l2.120-2.120M16.950 7.050l2.120-2.120"/>"#,
    ChevronRight => r#"<path d="m9 6 6 6-6 6"/>"#,
    ChevronDown => r#"<path d="m6 9 6 6 6-6"/>"#,
    Download => r#"<path d="M12 3v12M7 10l5 5 5-5M4 21h16"/>"#,
    Bag => r#"<path d="M5 8h14l1 13H4L5 8zM8.500 8V6.500a3.500 3.500 0 0 1 7 0V8"/>"#,
    Chart => r#"<path d="M21 12a9 9 0 1 1-9-9"/><path d="M21 8.500A9 9 0 0 0 15.500 3v5.500H21z"/>"#,
    Globe => r#"<circle cx="12" cy="12" r="9.500"/><path d="M2.500 12h19M12 2.500c3 3 3.800 6 3.800 9.500s-.8 6.500-3.800 9.500c-3-3-3.800-6-3.800-9.500S9 5.500 12 2.500z"/>"#,
    Layers => r#"<path d="M12 3 2.500 8 12 13l9.500-5L12 3zM2.500 12.500 12 17.500l9.500-5M2.500 17 12 22l9.500-5"/>"#,
    Sliders => r#"<path d="M4 6h9M17 6h3M4 12h3M11 12h9M4 18h11M19 18h1"/><circle cx="15" cy="6" r="2"/><circle cx="9" cy="12" r="2"/><circle cx="17" cy="18" r="2"/>"#,
    Copy => r#"<rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v1"/>"#,
    Archive => r#"<path d="M3 4h18v5H3zM5 9v11h14V9M10 13h4"/>"#,
    History => r#"<path d="M3 12a9 9 0 1 0 3-6.700L3 8"/><path d="M3 3v5h5M12 7v5l3.500 2"/>"#,
    ArrowLeft => r#"<path d="M19 12H5M11 6l-6 6 6 6"/>"#,
    File => r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8l-6-6z"/><path d="M14 2v6h6"/>"#,
    Terminal => r#"<path d="m5 7 5 5-5 5M12 18h7"/>"#,
    Shield => r#"<path d="M12 2.500 4 5.500v6c0 5 3.400 8.500 8 10 4.600-1.500 8-5 8-10v-6l-8-3z"/>"#,
    Thermometer => r#"<path d="M14 14.76V4.5a2.5 2.5 0 0 0-5 0v10.26a4.5 4.5 0 1 0 5 0z"/><path d="M11.5 9v7"/>"#,
    Package => r#"<path d="M21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16z"/><path d="M3.27 6.96 12 12l8.73-5.04M12 22V12"/>"#,
    Eraser => r#"<path d="m7 21-4.3-4.3c-1-1-1-2.5 0-3.4l9.6-9.6c1-1 2.5-1 3.4 0l5.6 5.6c1 1 1 2.5 0 3.4L13 21"/><path d="M22 21H7M5 11l9 9"/>"#,
    Power => r#"<path d="M18.36 6.64a9 9 0 1 1-12.73 0M12 2v10"/>"#,
    Computer => r#"<rect x="2" y="3" width="20" height="14" rx="2"/><path d="M8 21h8M12 17v4"/>"#,
    Search => r#"<circle cx="11" cy="11" r="7"/><path d="m21 21-4.9-4.9"/>"#,
    Play => r#"<path d="M6 4l13 8-13 8V4z"/>"#,
    Stop => r#"<rect x="5" y="5" width="14" height="14" rx="2"/>"#,
    Folder => r#"<path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/>"#,
    Eye => r#"<path d="M1 12s4-7 11-7 11 7 11 7-4 7-11 7S1 12 1 12z"/><circle cx="12" cy="12" r="3"/>"#,
    EyeOff => r#"<path d="M10.7 5.1A10 10 0 0 1 12 5c7 0 11 7 11 7a18 18 0 0 1-2.2 3M6.6 6.6A18 18 0 0 0 1 12s4 7 11 7a10.500 10.500 0 0 0 5.400-1.600M9.900 9.900a3 3 0 0 0 4.200 4.200M2 2l20 20"/>"#,
    Plus => r#"<path d="M12 5v14M5 12h14"/>"#,
    Refresh => r#"<path d="M23 4v6h-6M1 20v-6h6"/><path d="M3.51 9a9 9 0 0 1 14.85-3.36L23 10M1 14l4.64 4.36A9 9 0 0 0 20.49 15"/>"#,
    Close => r#"<path d="M18 6 6 18M6 6l12 12"/>"#,
    Check => r#"<path d="M20 6 9 17l-5-5"/>"#,
    Warning => r#"<path d="M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0zM12 9v4M12 17h.01"/>"#,
    Information => r#"<circle cx="12" cy="12" r="10"/><path d="M12 16v-4M12 8h.01"/>"#,
    Pencil => r#"<path d="M17 3a2.83 2.83 0 1 1 4 4L7.5 20.5 2 22l1.500-5.500L17 3z"/>"#,
    Trash => r#"<path d="M3 6h18M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2M10 11v6M14 11v6"/>"#,
    Fan => r#"<path d="M10.827 16.379a6.082 6.082 0 0 1-8.618-7.002l5.412 1.450a6.082 6.082 0 0 1 7.002-8.618l-1.450 5.412a6.082 6.082 0 0 1 8.618 7.002l-5.412-1.450a6.082 6.082 0 0 1-7.002 8.618l1.450-5.412Z"/><path d="M12 12v.01"/>"#,
    Drive => r#"<path d="M22 12H2M5.45 5.110 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.450-6.890A2 2 0 0 0 16.760 4H7.240a2 2 0 0 0-1.790 1.110zM6 16h.01M10 16h.01"/>"#,
    ArrowUp => r#"<path d="M12 19V5M6 11l6-6 6 6"/>"#,
    ArrowDown => r#"<path d="M12 5v14M6 13l6 6 6-6"/>"#,
}

/// A symbol in the given size and colour.
pub fn icon<'a>(icon: Icon, size: f32, tint: Tint) -> Svg<'a, Theme> {
    svg(svg::Handle::from_memory(icon.source())).width(size).height(size).style(theme::symbol(tint))
}
