//! The pleco that opens `pureko`, the site's badge in terminal cells: it surfaces while the
//! first scans start, works its sucker disc and says its name. Any key skips it.

use ratatui::Frame;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

/// A cell holds 2x2 pixels and is about twice as tall as it is wide, so 40 by 20 is square.
/// A row is its glyphs, then two letters a cell: the glyph's colour and the one behind it.
type Face = [(&'static str, &'static str); 20];
const WIDTH: u16 = 40;
const HEIGHT: u16 = 20;

// art: begin, made by art/ascii.py from art/mark.svg
/// The sucker disc wide open.
const OPEN: Face = [
    ("                                        ", "................................................................................"),
    ("                            ▄▄▄▄▖       ", "........................................................o.o.o.o.o..............."),
    ("            ▗▄▄▟███████▄▄▄█▀▀▀▀███▄     ", "........................c.c.c.c.c.c.c.c.c.c.c.c.c.o.o.ododododo.o.o.o..........."),
    ("         ▄▟███████████▀▘▛▘██▄▄██▀▀█▙    ", "..................c.c.c.c.c.c.c.c.c.c.c.c.c.cocoododd.d.ododo.o.ododo.o........."),
    ("       ▄███████████▛▀█▀▀▜███████▌██▜▌   ", "..............c.c.c.c.c.c.c.c.c.c.c.c.cocoo.odododo.o.o.o.o.o.o.odd.d.odo......."),
    ("     ▄█████████▀▀██▀▘█▗▄█████████▙▄▟█▖  ", "..........c.c.c.c.c.c.c.c.c.c.cocoo.o.ododd.ododo.o.o.o.o.o.o.o.o.odododo.o....."),
    ("    ▟████████▘▛▝▜█▙▄▟███▄▄▄▄▄▄▄▄██████  ", "........c.c.c.c.c.c.c.c.c.coo.o.o.o.odododo.o.o.cocococococococoo.o.o.o.o.o....."),
    ("   ▐████████▘█▙▄█▛▀▘▄▟██▀▀▀▀▀▀███▄████  ", "......c.c.c.c.c.c.c.c.c.coo.o.o.o.odododcdcdc.c.c.c.c.c.c.c.c.c.c.coo.o.o.o....."),
    ("   ████████▘███▛▘█▗███▀       ▝███▖██▛  ", "......c.c.c.c.c.c.c.c.coo.o.o.ododd.cdc.c.c.c...............c.c.c.c.coo.o.o....."),
    ("  ▐███████▘▘█████▗███▌         ███▘█▘   ", "....c.c.c.c.c.c.c.c.coodd.d.d.d.d.cdc.c.c.c...................c.c.c.coo.o......."),
    ("  ▐█████▀▛██████▗████▙▖      ▗▟██▜█▌    ", "....c.c.c.c.c.c.coodd.d.d.d.d.d.cdc.c.c.c.c.c.............c.c.c.c.coc.c........."),
    ("  ▝███▛▘▛██████▝█▀▜█████▄▄▄▟███▀▘██▌    ", "....c.c.c.c.cocoodd.d.d.d.d.d.cdc.cdcdc.c.c.c.c.c.c.c.c.c.c.c.cocoo.c.c........."),
    ("   ██▀██▄▄▟██████▄▖▝▀▜██████▀▀▀█▟▟█     ", "......c.c.coo.o.odododo.o.o.o.o.o.ododcdcdcdc.c.c.c.c.c.cdcdodd.odcoc..........."),
    ("   ▝▘███▛▀▀▀▀▀▜████▙▄▄▄▄▄▄▄██▗▄█▟█▘     ", "......c.coo.o.o.odododododododo.o.o.o.ododododododododd.d.ododo.coc.c..........."),
    ("    ▝█▀████████▝▜██████████████▟█▘      ", "........o.o.odd.d.d.d.d.d.d.d.ododo.o.o.o.o.o.o.o.o.o.o.o.o.o.coc.c............."),
    ("     ▝▜████▗▄▟████████████████▗▛▘       ", "..........d.d.d.d.d.d.odododo.o.o.o.o.o.o.o.o.o.o.o.o.o.o.o.coc.c..............."),
    ("       ▝▀▄████▛▀▘██████▀█████▛▘         ", "..............d.d.odo.o.o.o.odododd.d.d.d.d.d.odo.o.o.o.o.o.o..................."),
    ("          ▀▜▛▘███████████▝▀▀            ", "....................o.o.ododd.d.d.d.d.d.d.d.d.d.d.ododo........................."),
    ("              ▝▀▀▀▀▀▀▀▀▘                ", "............................d.d.d.d.d.d.d.d.d.d................................."),
    ("                                        ", "................................................................................"),
];
/// The sucker disc pursing.
const HALF: Face = [
    ("                                        ", "................................................................................"),
    ("                            ▄▄▄▄▖       ", "........................................................o.o.o.o.o..............."),
    ("            ▗▄▄▟███████▄▄▄█▀▀▀▀███▄     ", "........................c.c.c.c.c.c.c.c.c.c.c.c.c.o.o.ododododo.o.o.o..........."),
    ("         ▄▟███████████▀▘▛▘██▄▄██▀▀█▙    ", "..................c.c.c.c.c.c.c.c.c.c.c.c.c.cocoododd.d.ododo.o.ododo.o........."),
    ("       ▄███████████▛▀█▀▀▜███████▌██▜▌   ", "..............c.c.c.c.c.c.c.c.c.c.c.c.cocoo.odododo.o.o.o.o.o.o.odd.d.odo......."),
    ("     ▄█████████▀▀██▀▘█▗▄█████████▙▄▟█▖  ", "..........c.c.c.c.c.c.c.c.c.c.cocoo.o.ododd.ododo.o.o.o.o.o.o.o.o.odododo.o....."),
    ("    ▟████████▘▛▝▜█▙▄▟███▄▄▄▄▄▄▄▄██████  ", "........c.c.c.c.c.c.c.c.c.coo.o.o.o.odododo.o.o.cocococococococoo.o.o.o.o.o....."),
    ("   ▐████████▘█▙▄█▛▀▘▄▟███████████▄████  ", "......c.c.c.c.c.c.c.c.c.coo.o.o.o.odododcdcdc.c.c.c.c.c.c.c.c.c.c.coo.o.o.o....."),
    ("   ████████▘███▛▘█▗█████▀▘  ▝█████▖██▛  ", "......c.c.c.c.c.c.c.c.coo.o.o.ododd.cdc.c.c.c.c.c.c.....c.c.c.c.c.c.coo.o.o....."),
    ("  ▐███████▘▘█████▗█████▌     ▟████▘█▘   ", "....c.c.c.c.c.c.c.c.coodd.d.d.d.d.cdc.c.c.c.c.c...........c.c.c.c.c.coo.o......."),
    ("  ▐█████▀▛██████▗███████▄▄▄▄█████▜█▌    ", "....c.c.c.c.c.c.coodd.d.d.d.d.d.cdc.c.c.c.c.c.c.c.c.c.c.c.c.c.c.c.coc.c........."),
    ("  ▝███▛▘▛██████▝█▀▜████████████▀▘██▌    ", "....c.c.c.c.cocoodd.d.d.d.d.d.cdc.cdcdc.c.c.c.c.c.c.c.c.c.c.c.cocoo.c.c........."),
    ("   ██▀██▄▄▟██████▄▖▝▀▜██████▀▀▀█▟▟█     ", "......c.c.coo.o.odododo.o.o.o.o.o.ododcdcdcdc.c.c.c.c.c.cdcdodd.odcoc..........."),
    ("   ▝▘███▛▀▀▀▀▀▜████▙▄▄▄▄▄▄▄██▗▄█▟█▘     ", "......c.coo.o.o.odododododododo.o.o.o.ododododododododd.d.ododo.coc.c..........."),
    ("    ▝█▀████████▝▜██████████████▟█▘      ", "........o.o.odd.d.d.d.d.d.d.d.ododo.o.o.o.o.o.o.o.o.o.o.o.o.o.coc.c............."),
    ("     ▝▜████▗▄▟████████████████▗▛▘       ", "..........d.d.d.d.d.d.odododo.o.o.o.o.o.o.o.o.o.o.o.o.o.o.o.coc.c..............."),
    ("       ▝▀▄████▛▀▘██████▀█████▛▘         ", "..............d.d.odo.o.o.o.odododd.d.d.d.d.d.odo.o.o.o.o.o.o..................."),
    ("          ▀▜▛▘███████████▝▀▀            ", "....................o.o.ododd.d.d.d.d.d.d.d.d.d.d.ododo........................."),
    ("              ▝▀▀▀▀▀▀▀▀▘                ", "............................d.d.d.d.d.d.d.d.d.d................................."),
    ("                                        ", "................................................................................"),
];
/// The sucker disc nearly shut.
const SHUT: Face = [
    ("                                        ", "................................................................................"),
    ("                            ▄▄▄▄▖       ", "........................................................o.o.o.o.o..............."),
    ("            ▗▄▄▟███████▄▄▄█▀▀▀▀███▄     ", "........................c.c.c.c.c.c.c.c.c.c.c.c.c.o.o.ododododo.o.o.o..........."),
    ("         ▄▟███████████▀▘▛▘██▄▄██▀▀█▙    ", "..................c.c.c.c.c.c.c.c.c.c.c.c.c.cocoododd.d.ododo.o.ododo.o........."),
    ("       ▄███████████▛▀█▀▀▜███████▌██▜▌   ", "..............c.c.c.c.c.c.c.c.c.c.c.c.cocoo.odododo.o.o.o.o.o.o.odd.d.odo......."),
    ("     ▄█████████▀▀██▀▘█▗▄█████████▙▄▟█▖  ", "..........c.c.c.c.c.c.c.c.c.c.cocoo.o.ododd.ododo.o.o.o.o.o.o.o.o.odododo.o....."),
    ("    ▟████████▘▛▝▜█▙▄▟███▄▄▄▄▄▄▄▄██████  ", "........c.c.c.c.c.c.c.c.c.coo.o.o.o.odododo.o.o.cocococococococoo.o.o.o.o.o....."),
    ("   ▐████████▘█▙▄█▛▀▘▄▟███████████▄████  ", "......c.c.c.c.c.c.c.c.c.coo.o.o.o.odododcdcdc.c.c.c.c.c.c.c.c.c.c.coo.o.o.o....."),
    ("   ████████▘███▛▘█▗███████▀███████▖██▛  ", "......c.c.c.c.c.c.c.c.coo.o.o.ododd.cdc.c.c.c.c.c.c.c.c.c.c.c.c.c.c.coo.o.o....."),
    ("  ▐███████▘▘█████▗███████  ▐██████▘█▘   ", "....c.c.c.c.c.c.c.c.coodd.d.d.d.d.cdc.c.c.c.c.c.c.....c.c.c.c.c.c.c.coo.o......."),
    ("  ▐█████▀▛██████▗████████████████▜█▌    ", "....c.c.c.c.c.c.coodd.d.d.d.d.d.cdc.c.c.c.c.c.c.c.c.c.c.c.c.c.c.c.coc.c........."),
    ("  ▝███▛▘▛██████▝█▀▜████████████▀▘██▌    ", "....c.c.c.c.cocoodd.d.d.d.d.d.cdc.cdcdc.c.c.c.c.c.c.c.c.c.c.c.cocoo.c.c........."),
    ("   ██▀██▄▄▟██████▄▖▝▀▜██████▀▀▀█▟▟█     ", "......c.c.coo.o.odododo.o.o.o.o.o.ododcdcdcdc.c.c.c.c.c.cdcdodd.odcoc..........."),
    ("   ▝▘███▛▀▀▀▀▀▜████▙▄▄▄▄▄▄▄██▗▄█▟█▘     ", "......c.coo.o.o.odododododododo.o.o.o.ododododododododd.d.ododo.coc.c..........."),
    ("    ▝█▀████████▝▜██████████████▟█▘      ", "........o.o.odd.d.d.d.d.d.d.d.ododo.o.o.o.o.o.o.o.o.o.o.o.o.o.coc.c............."),
    ("     ▝▜████▗▄▟████████████████▗▛▘       ", "..........d.d.d.d.d.d.odododo.o.o.o.o.o.o.o.o.o.o.o.o.o.o.o.coc.c..............."),
    ("       ▝▀▄████▛▀▘██████▀█████▛▘         ", "..............d.d.odo.o.o.o.odododd.d.d.d.d.d.odo.o.o.o.o.o.o..................."),
    ("          ▀▜▛▘███████████▝▀▀            ", "....................o.o.ododd.d.d.d.d.d.d.d.d.d.d.ododo........................."),
    ("              ▝▀▀▀▀▀▀▀▀▘                ", "............................d.d.d.d.d.d.d.d.d.d................................."),
    ("                                        ", "................................................................................"),
];
// art: end

const TAGLINE: &str = "eats the junk off your disk";
/// Ticks spent surfacing; then the mouth opens, gulps and opens again; then a rest.
const RISE: u32 = 6;
const CHOMP: [&Face; 6] = [&HALF, &OPEN, &HALF, &SHUT, &HALF, &OPEN];
pub const TICKS: u32 = RISE + CHOMP.len() as u32 + 6;

/// Where the name goes: under the face when there is room, else beside it (an 80x24 terminal).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Place {
    Below,
    Beside,
}
const GAP: u16 = 3;

fn place(width: u16, height: u16) -> Option<Place> {
    let name = TAGLINE.len() as u16;
    if width >= WIDTH + 4 && height >= HEIGHT + 5 {
        Some(Place::Below)
    } else if width >= WIDTH + GAP + name + 4 && height > HEIGHT {
        Some(Place::Beside)
    } else {
        None
    }
}

/// Only on a screen that shows it whole, with its name.
pub fn fits(width: u16, height: u16) -> bool {
    place(width, height).is_some()
}

/// The mark's colours, exact where the terminal takes 24-bit colour, else the nearest of 256.
fn colour(letter: u8, rgb: bool) -> Color {
    match (letter, rgb) {
        (b'c', true) => Color::Rgb(244, 235, 221),
        (b'c', false) => Color::Indexed(255),
        (b'o', true) => Color::Rgb(242, 90, 44),
        (b'o', false) => Color::Indexed(202),
        (b'd', true) => Color::Rgb(184, 64, 28),
        (b'd', false) => Color::Indexed(130),
        _ => Color::Reset,
    }
}

fn truecolor() -> bool {
    std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit")
}

fn row(&(glyphs, colours): &(&'static str, &'static str), rgb: bool) -> Line<'static> {
    let cells = glyphs.chars().zip(colours.as_bytes().chunks(2));
    let spans = cells.map(|(g, c)| Span::styled(g.to_string(), Style::new().fg(colour(c[0], rgb)).bg(colour(c[1], rgb))));
    Line::from(spans.collect::<Vec<_>>())
}

fn face(step: u32) -> &'static Face {
    match step.checked_sub(RISE + 1) {
        None => &SHUT,
        Some(n) => CHOMP.get(n as usize).copied().unwrap_or(&OPEN),
    }
}

pub fn draw(f: &mut Frame, step: u32) {
    let area = f.area();
    let Some(place) = place(area.width, area.height) else { return };
    let name = TAGLINE.len() as u16;
    let (home, words, align) = match place {
        Place::Below => {
            let x = area.x + (area.width - WIDTH) / 2;
            let y = area.y + (area.height - HEIGHT - 4) / 2;
            (Rect::new(x, y, WIDTH, HEIGHT), Rect::new(area.x, y + HEIGHT + 2, area.width, 2), Alignment::Center)
        }
        Place::Beside => {
            let x = area.x + (area.width - WIDTH - GAP - name) / 2;
            let y = area.y + (area.height - HEIGHT) / 2;
            (Rect::new(x, y, WIDTH, HEIGHT), Rect::new(x + WIDTH + GAP, y + HEIGHT / 2 - 1, name, 2), Alignment::Left)
        }
    };
    // Ease out (1 - (1 - t)^3) from below the screen: fast, then it settles.
    let s = step.min(RISE);
    let below = u32::from(area.bottom() - home.y);
    let risen = below * (RISE.pow(3) - (RISE - s).pow(3)) / RISE.pow(3);
    let y = area.bottom() - u16::try_from(risen).unwrap_or(0);
    let shown = Rect { y, height: (area.bottom() - y).min(HEIGHT), ..home };
    let rgb = truecolor();
    let rows: Vec<Line> = face(step).iter().map(|r| row(r, rgb)).collect();
    f.render_widget(Paragraph::new(rows), shown);

    if step > RISE + 1 {
        let orange = colour(b'o', rgb);
        let name = vec![" pureko ".bold().fg(Color::Black).bg(orange), " プレコ".fg(orange)];
        let lines = vec![Line::from(name), Line::from(TAGLINE).dark_gray()];
        f.render_widget(Paragraph::new(lines).alignment(align), words);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(width: u16, height: u16, step: u32) -> Vec<String> {
        let backend = ratatui::backend::TestBackend::new(width, height);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, step)).unwrap();
        let buf = terminal.backend().buffer();
        (0..height).map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect()).collect()
    }

    fn face_at(screen: &[String], x: usize, y: usize) -> Vec<String> {
        let rows = &screen[y..y + usize::from(HEIGHT)];
        rows.iter().map(|row| row.chars().skip(x).take(40).collect::<String>().trim_end().to_owned()).collect()
    }

    fn glyphs(face: &Face) -> Vec<&str> {
        face.iter().map(|(g, _)| g.trim_end()).collect()
    }

    #[test]
    fn every_face_is_square_and_the_same_size() {
        assert_eq!(WIDTH, 2 * HEIGHT);
        for face in [&OPEN, &HALF, &SHUT] {
            for (g, c) in face {
                assert_eq!(g.chars().count(), usize::from(WIDTH));
                assert_eq!(c.len(), 2 * usize::from(WIDTH), "two colour letters a cell");
                assert!(c.bytes().all(|l| b".cod".contains(&l)));
            }
        }
    }

    #[test]
    fn it_surfaces_from_below_and_lands_with_its_mouth_open() {
        assert!(screen(100, 30, 0).iter().all(|row| row.trim().is_empty()), "nothing before it surfaces");
        let landed = screen(100, 30, TICKS);
        assert_eq!(face_at(&landed, 30, 3), glyphs(&OPEN));
        assert!(landed[25].contains("pureko"), "the name sits under the face");
    }

    #[test]
    fn on_an_80_by_24_terminal_the_name_moves_beside_it() {
        let landed = screen(80, 24, TICKS);
        assert_eq!(face_at(&landed, 5, 2), glyphs(&OPEN));
        assert!(landed[11].contains("pureko"));
        assert!(!fits(79, 20));
    }
}
