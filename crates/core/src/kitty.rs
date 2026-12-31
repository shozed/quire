//! Colour themes of kitty, the terminal. They have eight colours, once plain and once bright, of which those that
//! Quire has are picked. Where none of them would do, one is mixed.

use crate::Color;

/// Red, green and blue.
pub type Rgb = [u8; 3];

#[derive(Clone, Debug, PartialEq)]
pub struct Scheme {
    /// Whether it is for where the app is dark.
    pub dark: bool,
    /// By their place in `Color::ALL`.
    pub colors: [Rgb; Color::ALL.len()],
}

impl Scheme {
    /// Reads a file of kitty's. One without a background, a foreground and its eight colours is no theme.
    pub fn read(text: &str) -> Option<Self> {
        let (mut background, mut foreground) = (None, None);
        let mut own: [Option<Rgb>; 16] = [None; 16];
        for line in text.lines() {
            let mut words = line.split_whitespace();
            let (Some(key), Some(color)) = (words.next(), words.next().and_then(parse)) else {
                continue;
            };
            match key {
                "background" => background = Some(color),
                "foreground" => foreground = Some(color),
                _ => {
                    let index = key
                        .strip_prefix("color")
                        .and_then(|index| index.parse::<usize>().ok());
                    if let Some(place) = index.and_then(|index| own.get_mut(index)) {
                        *place = Some(color);
                    }
                }
            }
        }
        let (background, foreground) = (background?, foreground?);
        let mut plain = [[0; 3]; 8];
        for (color, own) in plain.iter_mut().zip(own) {
            *color = own?;
        }
        let [_, red, green, yellow, blue, magenta, _, _] = plain;
        // Black, white and what is as good as gray are no colours to look for. The bright black is often a brown.
        let inks: Vec<Rgb> = own
            .into_iter()
            .enumerate()
            .filter(|(place, _)| !matches!(place % 8, 0 | 7))
            .filter_map(|(_, color)| color.filter(|color| hue(*color).is_some()))
            .collect();
        let far = |color: Rgb, wanted: f32| {
            hue(color).map_or(360., |hue| ((hue - wanted + 540.) % 360. - 180.).abs())
        };
        // The nearest to a hue that nobody would take for one of these.
        let other = |wanted: f32, within: f32, taken: &[Rgb]| {
            inks.iter()
                .copied()
                .filter(|ink| far(*ink, wanted) <= within)
                .filter(|ink| taken.iter().all(|taken| apart(*ink, *taken)))
                .min_by(|a, b| far(*a, wanted).total_cmp(&far(*b, wanted)))
        };
        // Themes are free in what they have for each, so the one it is meant to be only comes first.
        let near = |first: Rgb, wanted: f32, within: f32| {
            if far(first, wanted) <= within {
                return Some(first);
            }
            other(wanted, within, &[])
        };
        let red = near(red, 0., 20.).unwrap_or(red);
        let yellow = near(yellow, 52., 20.).unwrap_or(yellow);
        let orange = other(27., 13., &[red, yellow]).unwrap_or(mix(red, yellow, 0.5));
        let purple = near(magenta, 270., 40.).unwrap_or(magenta);
        let pink = near(magenta, 325., 30.)
            .filter(|pink| *pink != purple)
            .or_else(|| other(325., 30., &[purple, red]))
            .unwrap_or(mix(purple, red, 0.5));
        // To be read, but fainter than the text is.
        let plainest = contrast(foreground, background);
        let gray = own[8].filter(|gray| (2.5..plainest).contains(&contrast(*gray, background)));
        Some(Self {
            dark: light(background) < light(foreground),
            colors: Color::ALL.map(|color| match color {
                Color::Gray => gray.unwrap_or(mix(background, foreground, 0.6)),
                Color::Brown => mix(orange, mix(background, foreground, 0.5), 0.45),
                Color::Orange => orange,
                Color::Yellow => yellow,
                Color::Green => near(green, 120., 55.).unwrap_or(green),
                Color::Blue => near(blue, 215., 35.).unwrap_or(blue),
                Color::Purple => purple,
                Color::Pink => pink,
                Color::Red => red,
            }),
        })
    }
}

/// `#1e1f28` or `#fff`.
fn parse(text: &str) -> Option<Rgb> {
    let hex = text
        .strip_prefix('#')
        .filter(|hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit()))?;
    let part = |from: usize, long: usize| {
        u8::from_str_radix(&hex[from * long..(from + 1) * long], 16).ok()
    };
    match hex.len() {
        6 => Some([part(0, 2)?, part(1, 2)?, part(2, 2)?]),
        3 => Some([part(0, 1)? * 17, part(1, 1)? * 17, part(2, 1)? * 17]),
        _ => None,
    }
}

/// So much of the second in the first.
fn mix(one: Rgb, other: Rgb, much: f32) -> Rgb {
    std::array::from_fn(|part| {
        let (one, other) = (f32::from(one[part]), f32::from(other[part]));
        (one + (other - one) * much).round() as u8
    })
}

/// Whether they can be told from each other at a glance.
fn apart(one: Rgb, other: Rgb) -> bool {
    let parts = one.iter().zip(other);
    parts.map(|(one, other)| u32::from(one.abs_diff(other))).sum::<u32>() >= 40
}

/// In degrees, if it is more than a gray.
fn hue(color: Rgb) -> Option<f32> {
    let [red, green, blue] = color.map(f32::from);
    let (most, least) = (red.max(green).max(blue), red.min(green).min(blue));
    let range = most - least;
    if range < 24. || range < most * 0.2 {
        return None;
    }
    let sixth = if most == red {
        (green - blue) / range
    } else if most == green {
        (blue - red) / range + 2.
    } else {
        (red - green) / range + 4.
    };
    Some((sixth * 60. + 360.) % 360.)
}

/// How light it is to the eye, from 0 to 1.
fn light(color: Rgb) -> f32 {
    let [red, green, blue] = color.map(|part| (f32::from(part) / 255.).powf(2.2));
    red * 0.2126 + green * 0.7152 + blue * 0.0722
}

fn contrast(one: Rgb, other: Rgb) -> f32 {
    let (one, other) = (light(one), light(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: &str = "\
## name: Night
background #1e1f28
foreground   #f8f8f2
selection_background #44475a
url_color blue
# color1 #000000
color0 #000000
color1 #ff5555
color2 #50fa7b
color3 #f0fa8b
color4 #bd92f8
color5 #ff78c5
color6 #8ae9fc
color7 #bbb
color8 #545454
color9 #ff5454
color240 #585858
";

    fn of(scheme: &Scheme, color: Color) -> Rgb {
        scheme.colors[color as usize]
    }

    #[test]
    fn a_theme_is_read_with_the_colour_that_fits_each_name() {
        let scheme = Scheme::read(DARK).unwrap();
        assert!(scheme.dark);
        assert_eq!(of(&scheme, Color::Red), [0xff, 0x55, 0x55]);
        assert_eq!(of(&scheme, Color::Green), [0x50, 0xfa, 0x7b]);
        // What it has for blue is a purple, and what it has for cyan is nearest to a blue.
        assert_eq!(of(&scheme, Color::Purple), [0xbd, 0x92, 0xf8]);
        assert_eq!(of(&scheme, Color::Blue), [0x8a, 0xe9, 0xfc]);
        assert_eq!(of(&scheme, Color::Pink), [0xff, 0x78, 0xc5]);
        // It has none for these.
        assert_eq!(
            of(&scheme, Color::Orange),
            mix([0xff, 0x55, 0x55], [0xf0, 0xfa, 0x8b], 0.5)
        );
        assert!(contrast(of(&scheme, Color::Gray), [0x1e, 0x1f, 0x28]) >= 2.5);
    }

    #[test]
    fn no_colour_is_taken_for_two_names() {
        // Soho Night of the London Seasonal Themes, which has neither an orange nor a purple.
        let own = [
            "2a221a", "d4574a", "8fae5e", "e8b04a", "6a8fb5", "d96aa5", "9ab8a8", "ebe0c8", "6b5a48",
            "e87765", "aac874", "f4c560", "88a8c8", "ed85b8", "b8cebd", "f8eed2",
        ];
        let mut text = "background #1a1612\nforeground #ebe0c8\n".to_owned();
        for (index, color) in own.iter().enumerate() {
            text += &format!("color{index} #{color}\n");
        }
        let scheme = Scheme::read(&text).unwrap();
        for (color, wanted) in [
            (Color::Gray, "#6b5a48"),
            // Its gray is a brown, which was taken for an orange.
            (Color::Orange, "#de844a"),
            (Color::Yellow, "#e8b04a"),
            (Color::Purple, "#d96aa5"),
            (Color::Pink, "#ed85b8"),
            (Color::Red, "#d4574a"),
        ] {
            assert_eq!(of(&scheme, color), parse(wanted).unwrap(), "{color:?}");
        }
    }

    #[test]
    fn a_light_theme_is_known_by_its_background() {
        let light = DARK
            .replace("#1e1f28", "#fdf6e3")
            .replace("#f8f8f2", "#657b83");
        let scheme = Scheme::read(&light).unwrap();
        assert!(!scheme.dark);
        // The gray it has is for the dark, and stands out more than its text.
        assert_eq!(
            of(&scheme, Color::Gray),
            mix([0xfd, 0xf6, 0xe3], [0x65, 0x7b, 0x83], 0.6)
        );
    }

    #[test]
    fn what_is_no_theme_is_not_taken_for_one() {
        assert_eq!(Scheme::read(""), None);
        assert_eq!(
            Scheme::read("font_size 12\nbackground #000\nforeground #fff"),
            None
        );
        assert_eq!(
            Scheme::read(&DARK.replace("color4 #bd92f8", "color4 #bd92")),
            None
        );
        assert_eq!(Scheme::read(&DARK.replace("#ff5555", "#fé55")), None);
    }
}
