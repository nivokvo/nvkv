//! Streaming OSC 1337 `File=inline=1` extractor (iTerm2 inline images).
//!
//! A sender that shows pictures inline writes `ESC ] 1337 ; File=…:<base64> BEL`
//! when the terminal advertises iTerm2 image support. tty7's client parses the
//! grid with `alacritty_terminal`, whose OSC handler keeps only the sequences it
//! knows and drops the rest — so an inline image would reach nobody. The daemon
//! taps the bytes here instead, for the same reasons it does for kitty graphics
//! (see [`crate::core::kitty_graphics`]): the payload is lifted out *before* the
//! replay ring, decoded once, and forwarded out-of-band as an ordinary [`Image`]
//! frame, which the client already knows how to place.
//!
//! Only `File=` with `inline=1` is ours. `ReportCellSize` is answered with the
//! pane's cell size, the way iTerm2 answers it, because that is what a sender
//! measures its pictures against. Everything else — other OSC 1337 subcommands,
//! other OSC identifiers, CSI, DCS — is handed on byte for byte, including across
//! a read boundary.
//!
//! Thumbnails: an image is shown at most [`MAX_THUMBNAIL_ROWS`] rows tall, width
//! scaled to keep the aspect ratio, and those rows are **reserved** — the stream
//! gets a newline per row after the image, so the sender's next line starts
//! below the picture instead of on top of it. iTerm2 gives an inline image its
//! own space this way; kitty images keep their own placement rules.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

use crate::core::kitty_graphics::{INLINE_ID_BASE, Image, WireFormat};

/// The bytes that open an OSC 1337 sequence. A chunk that cannot hold any part
/// of this (or a prefix of it at its tail) takes the borrowed fast path.
const PREFIX: &[u8] = b"\x1b]1337;";

/// The `File=` subcommand, the only one that carries a picture.
const FILE: &[u8] = b"File=";

/// The query a sender measures its cells with — answered, not displayed.
const REPORT: &[u8] = b"ReportCellSize";

/// The args block (`name=…;inline=1`) is short by construction; anything past
/// this is not a header we can parse, and the sequence is dropped.
const MAX_ARGS: usize = 4096;

/// Cap on the reassembled payload. Same ceiling as kitty's: decoded it has to
/// fit a daemon→client frame, and this bounds what a stray stream of `File=`
/// sequences can pin in memory.
const MAX_PAYLOAD_BASE64: usize = 48 << 20;

/// Rows an inline image is capped to — a thumbnail in a transcript, not a
/// full-screen picture.
const MAX_THUMBNAIL_ROWS: u32 = 12;

/// What a chunk turned into.
pub enum Sniffed<'a> {
    /// Nothing of ours in here: the input, borrowed, unchanged.
    Plain(&'a [u8]),
    /// One or more images were lifted out. The `Output` runs are the bytes
    /// between them, in stream order, so the client can anchor an image to the
    /// cursor cell the sender drew it at.
    Segments(Vec<Segment>),
}

/// One ordered piece of a sniffed chunk.
#[derive(Debug)]
pub enum Segment {
    Output(Vec<u8>),
    Image(Image),
    /// Bytes to write back to the PTY for a query — `ReportCellSize` today.
    Reply(Vec<u8>),
}

/// Cell size in device pixels, for turning an image's pixel height into a row
/// count, plus the grid's own size for `width=50%`-style args. The pane's
/// `WinSize` carries all four; `0` means "not known yet".
#[derive(Default, Clone, Copy)]
pub struct CellSize {
    pub width: u16,
    pub height: u16,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Default)]
pub struct ItermImageSniffer {
    state: State,
    /// Bytes held while the sequence is still undecided, then its args.
    buf: Vec<u8>,
    /// Base64 payload, decoded once at the terminator.
    payload: Vec<u8>,
    cell: CellSize,
    next_id: u32,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    /// Holding an `ESC ]…` until it either matches [`PREFIX`] or turns out to
    /// be somebody else's sequence.
    Maybe,
    /// After the prefix: the subcommand, then a `File=` arg block up to its `:`.
    Body,
    /// Ours: reading the base64 payload up to its terminator.
    Payload,
    /// Held an `ESC` inside the body — a following `\` terminates.
    BodyEsc,
    /// Held an `ESC` inside the payload — a following `\` terminates.
    PayloadEsc,
    /// Ours but unparseable (`MAX_ARGS`, `MAX_PAYLOAD_BASE64`): swallowing up to
    /// the terminator. Silently, since its bytes are ours to drop.
    Drop,
    DropEsc,
}

impl ItermImageSniffer {
    pub fn new() -> Self {
        Self {
            next_id: INLINE_ID_BASE,
            ..Self::default()
        }
    }

    /// Tell the sniffer the pane's device-pixel cell size and grid size; the
    /// thumbnail cap is measured in rows, and a row is only a row once this is
    /// known.
    pub fn set_cell(&mut self, cell: CellSize) {
        self.cell = cell;
    }

    pub fn sniff<'a>(&mut self, bytes: &'a [u8]) -> Sniffed<'a> {
        if self.state == State::Ground
            && memchr::memmem::find(bytes, PREFIX).is_none()
            && !ends_with_opener_prefix(bytes)
        {
            return Sniffed::Plain(bytes);
        }
        let mut out: Vec<u8> = Vec::new();
        let mut segments: Vec<Segment> = Vec::new();
        for &b in bytes {
            match self.state {
                State::Ground => match b {
                    0x1b => {
                        self.buf.push(b);
                        self.state = State::Maybe;
                    }
                    _ => out.push(b),
                },
                // The `ESC` is held, not emitted: it may open a sequence that is
                // stripped, and a byte already written to a previous chunk's
                // output cannot be taken back. Everything it turns out not to be
                // is written out the moment the buffer stops being a prefix.
                State::Maybe => {
                    // A second ESC ends the held one — it was never the opener —
                    // but the newest ESC is held in its place: the two can be
                    // split across reads, and `\x1b\x1b]1337;…` is a literal ESC
                    // followed by our sequence.
                    if b == 0x1b {
                        out.append(&mut self.buf);
                        self.buf.push(b);
                        continue;
                    }
                    self.buf.push(b);
                    if !PREFIX.starts_with(&self.buf) {
                        out.append(&mut self.buf);
                        self.state = State::Ground;
                    } else if self.buf.len() == PREFIX.len() {
                        self.buf.clear();
                        self.state = State::Body;
                    }
                }
                // Everything between the prefix and the terminator is buffered,
                // so a subcommand can be told apart from a picture's args and a
                // query can be answered with what it asked for. Only while it can
                // still be one of ours: the moment the subcommand names another,
                // its bytes go out and the rest of it is somebody else's business.
                State::Body => match b {
                    b':' if self.buf.starts_with(FILE) => {
                        self.payload.clear();
                        self.state = State::Payload;
                    }
                    0x07 => self.end_body(b"\x07", &mut out, &mut segments),
                    0x1b => self.state = State::BodyEsc,
                    _ => {
                        self.buf.push(b);
                        let ours = self.buf.starts_with(FILE);
                        let maybe_ours = FILE.starts_with(&self.buf) || REPORT.starts_with(&self.buf);
                        if ours {
                            if self.buf.len() > MAX_ARGS {
                                self.state = State::Drop;
                            }
                        } else if !maybe_ours {
                            out.extend_from_slice(PREFIX);
                            out.append(&mut self.buf);
                            self.state = State::Ground;
                        }
                    }
                },
                State::BodyEsc => match b {
                    b'\\' => self.end_body(b"\x1b\\", &mut out, &mut segments),
                    // A mangled terminator: the sequence ended anyway, and the
                    // byte after the ESC starts the next one.
                    _ => {
                        self.end_body(b"\x1b", &mut out, &mut segments);
                        if b == 0x1b {
                            self.buf.push(b);
                            self.state = State::Maybe;
                        } else {
                            out.push(b);
                            self.state = State::Ground;
                        }
                    }
                },
                State::Payload => match b {
                    b'\n' | b'\r' | b' ' | b'\t' => {}
                    0x07 => self.finish(&mut out, &mut segments),
                    0x1b => self.state = State::PayloadEsc,
                    _ => {
                        self.payload.push(b);
                        if self.payload.len() > MAX_PAYLOAD_BASE64 {
                            self.payload.clear();
                            self.state = State::Drop;
                        }
                    }
                },
                State::PayloadEsc => match b {
                    b'\\' => self.finish(&mut out, &mut segments),
                    // A mangled terminator: the payload ended anyway, and the
                    // byte after the ESC starts the next sequence, so it goes
                    // back through the ground rules rather than being dropped.
                    _ => {
                        self.finish(&mut out, &mut segments);
                        if b == 0x1b {
                            self.buf.push(b);
                            self.state = State::Maybe;
                        } else {
                            out.push(b);
                            self.state = State::Ground;
                        }
                    }
                },
                State::Drop => match b {
                    0x07 => self.state = State::Ground,
                    0x1b => self.state = State::DropEsc,
                    _ => {}
                },
                State::DropEsc => match b {
                    b'\\' => self.state = State::Ground,
                    _ => self.state = State::Drop,
                },
            }
        }
        // Anything not ending in an image keeps accumulating in `out`; the
        // borrowed fast path already returned when the chunk held nothing of ours.
        if let Some(Segment::Output(buf)) = segments.last_mut() {
            buf.append(&mut out);
        } else if !out.is_empty() {
            segments.push(Segment::Output(std::mem::take(&mut out)));
        }
        Sniffed::Segments(segments)
    }

    /// A sequence that ended without a payload (BEL/ST straight after the body).
    /// Ours: a picture with no data, or a query to answer. Somebody else's: those
    /// bytes were never written out, so they go now, verbatim.
    fn end_body(&mut self, term: &[u8], out: &mut Vec<u8>, segments: &mut Vec<Segment>) {
        let body = std::mem::take(&mut self.buf);
        self.state = State::Ground;
        if body.starts_with(FILE) {
            self.emit_file(&body, Vec::new(), out, segments);
        } else if body == REPORT {
            if let Some(reply) = self.cell_report() {
                if !out.is_empty() {
                    segments.push(Segment::Output(std::mem::take(out)));
                }
                segments.push(Segment::Reply(reply));
            }
        } else {
            out.extend_from_slice(PREFIX);
            out.extend_from_slice(&body);
            out.extend_from_slice(term);
        }
    }

    /// The answer to `OSC 1337 ; ReportCellSize`. Senders size their pictures
    /// (and their text grids) from it, the way they do in iTerm2; without an
    /// answer they assume the smallest cell or skip inline images entirely.
    fn cell_report(&self) -> Option<Vec<u8>> {
        if self.cell.height == 0 || self.cell.width == 0 {
            return None;
        }
        Some(
            format!(
                "\x1b]1337;ReportCellSize={};{}\x1b\\",
                self.cell.height, self.cell.width
            )
            .into_bytes(),
        )
    }

    fn finish(&mut self, out: &mut Vec<u8>, segments: &mut Vec<Segment>) {
        let args = std::mem::take(&mut self.buf);
        let payload = std::mem::take(&mut self.payload);
        self.state = State::Ground;
        self.emit_file(&args, payload, out, segments);
    }

    fn emit_file(
        &mut self,
        args: &[u8],
        payload: Vec<u8>,
        out: &mut Vec<u8>,
        segments: &mut Vec<Segment>,
    ) {
        let header = Header::parse(args.strip_prefix(FILE).unwrap_or(args));
        if !header.inline {
            return;
        }
        let b64: Vec<u8> = payload
            .into_iter()
            .filter(|b| !b.is_ascii_whitespace())
            .collect();
        let Ok(data) = BASE64.decode(b64) else {
            return;
        };
        // `File=inline=1:` with nothing after the colon is a sender bug; a frame
        // carrying no pixels would only cost the client a decode to throw away.
        if data.is_empty() {
            return;
        }
        let (w, h) = image_dimensions(&data).unwrap_or((0, 0));
        let (cols, rows) = header.span(w, h, self.cell);
        if !out.is_empty() {
            segments.push(Segment::Output(std::mem::take(out)));
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(INLINE_ID_BASE);
        segments.push(Segment::Image(Image {
            id,
            number: 0,
            placement: 0,
            width: w,
            height: h,
            cols,
            rows,
            data,
            // `Png` means "encoded image file" on the wire: the client decodes
            // it with the `image` crate, which also reads the JPEG/GIF/WebP a
            // sender may put after `File=`.
            format: WireFormat::Png,
            compressed: false,
            inline: true,
        }));
        // Reserve the rows the picture covers: the sender's next line lands
        // below it, carriage-returned to the edge the image was anchored at.
        let mut reserve = Vec::with_capacity(rows as usize * 2);
        for _ in 0..rows {
            reserve.extend_from_slice(b"\r\n");
        }
        segments.push(Segment::Output(reserve));
    }
}

/// A parsed `File=` arg block.
struct Header {
    inline: bool,
    width: Size,
    height: Size,
}

#[derive(Clone, Copy)]
enum Size {
    /// `auto`, absent, or unparseable.
    Auto,
    /// `N` — cells.
    Cells(u32),
    /// `Npx`, measured against the device-pixel cell.
    Pixels(u32),
    /// `N%`, measured against the grid.
    Percent(u32),
}

impl Header {
    fn parse(args: &[u8]) -> Self {
        let mut header = Header {
            inline: false,
            width: Size::Auto,
            height: Size::Auto,
        };
        for field in args.split(|&b| b == b';') {
            let Some(eq) = field.iter().position(|&b| b == b'=') else {
                continue;
            };
            let value = String::from_utf8_lossy(&field[eq + 1..]);
            match &field[..eq] {
                b"inline" => header.inline = value.trim() == "1",
                b"width" => header.width = parse_size(&value),
                b"height" => header.height = parse_size(&value),
                _ => {}
            }
        }
        header
    }

    /// The cell span to display at: the source's aspect ratio, shrunk to a
    /// thumbnail unless the sender pinned an axis — and even then capped, since
    /// one `height=100%` from a full-screen TUI must not take the pane.
    fn span(&self, w: u32, h: u32, cell: CellSize) -> (u32, u32) {
        // A screenshot's own aspect is the only one worth keeping; with no
        // dimensions to read (a format we don't parse) assume a 16:10 window.
        let (fw, fh) = match (w, h) {
            (0, _) | (_, 0) => (16., 10.),
            (w, h) => (w.min(u16::MAX as u32) as f32, h.min(u16::MAX as u32) as f32),
        };
        // A pane that has not been sized yet has no cell to measure with; a
        // plausible default still gives a thumbnail the right shape.
        let cw = match cell.width {
            0 => 9.,
            w => f32::from(w),
        };
        let ch = match cell.height {
            0 => 18.,
            h => f32::from(h),
        };
        let pinned = (
            self.width.cells(cw, cell.cols),
            self.height.cells(ch, cell.rows),
        );
        let (cols, rows) = match pinned {
            (Some(c), Some(r)) => (c as f32, r as f32),
            (Some(c), None) => (c as f32, c as f32 * (fh / fw) * (cw / ch)),
            (None, Some(r)) => (r as f32 * (fw / fh) * (ch / cw), r as f32),
            (None, None) => (fw / cw, fh / ch),
        };
        // Fit both ways: a thumbnail may not cover more than a dozen rows, nor
        // run off the right edge, where nothing scrolls it back into view. The
        // width limit needs a sized grid; until there is one, height decides.
        let max_cols = match cell.cols {
            0 => f32::INFINITY,
            c => f32::from(c),
        };
        let scale = (MAX_THUMBNAIL_ROWS as f32 / rows)
            .min(max_cols / cols)
            .min(1.);
        (
            ((cols * scale).round() as u32).max(1),
            ((rows * scale).round() as u32).max(1),
        )
    }
}

impl Size {
    /// This axis in cells. `None` means the sender did not ask for one.
    fn cells(self, cell_px: f32, axis_cells: u16) -> Option<u32> {
        let n = match self {
            Size::Auto => return None,
            Size::Cells(n) => n,
            Size::Pixels(px) => (px as f32 / cell_px).round() as u32,
            Size::Percent(p) if axis_cells > 0 => {
                (f32::from(axis_cells) * p as f32 / 100.).round() as u32
            }
            Size::Percent(_) => return None,
        };
        Some(n.max(1))
    }
}

fn parse_size(value: &str) -> Size {
    let v = value.trim();
    if let Some(px) = v.strip_suffix("px") {
        return px.parse().map(Size::Pixels).unwrap_or(Size::Auto);
    }
    if let Some(pct) = v.strip_suffix('%') {
        return pct.parse().map(Size::Percent).unwrap_or(Size::Auto);
    }
    v.parse().map(Size::Cells).unwrap_or(Size::Auto)
}

/// The pixel size the client will decode, for the formats a screenshot comes in.
///
/// The daemon has no image decoder on purpose (the `image` crate belongs to the
/// GUI), but the pixel size is all the thumbnail needs, and every format carries
/// it in a fixed header. `None` means "unknown", which the span treats as a
/// 16:10 window rather than a 1×1 sliver.
fn image_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
    if data.starts_with(PNG_MAGIC) {
        let w = u32::from_be_bytes(data.get(16..20)?.try_into().ok()?);
        let h = u32::from_be_bytes(data.get(20..24)?.try_into().ok()?);
        return (w > 0 && h > 0).then_some((w, h));
    }
    if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        let w = u16::from_le_bytes(data.get(6..8)?.try_into().ok()?);
        let h = u16::from_le_bytes(data.get(8..10)?.try_into().ok()?);
        return (w > 0 && h > 0).then_some((u32::from(w), u32::from(h)));
    }
    jpeg_dimensions(data).or_else(|| webp_dimensions(data))
}

/// Walk the JPEG segment chain to the first start-of-frame, the only place the
/// frame size is written. Entropy-coded data never has to be scanned: the SOF
/// comes before the first SOS, and a file that reaches SOS first cannot be sized.
fn jpeg_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    while data.starts_with(&[0xFF, 0xD8]) && i + 3 < data.len() {
        if data[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = data[i + 1];
        match marker {
            // Fill byte, then the real marker.
            0xFF => i += 1,
            // Standalone markers carrying no length field.
            0xD8 | 0x01 | 0xD0..=0xD7 => i += 2,
            // End of image or start of scan before any frame header.
            0xD9 | 0xDA => return None,
            // FF Cx, length(2), precision(1), height(2), width(2).
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                let h = u16::from_be_bytes(data.get(i + 5..i + 7)?.try_into().ok()?);
                let w = u16::from_be_bytes(data.get(i + 7..i + 9)?.try_into().ok()?);
                return (w > 0 && h > 0).then_some((u32::from(w), u32::from(h)));
            }
            _ => {
                let len = usize::from(u16::from_be_bytes([data[i + 2], data[i + 3]]));
                if len < 2 {
                    return None;
                }
                i += 2 + len;
            }
        }
    }
    None
}

fn webp_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 30 || &data[..4] != b"RIFF" || &data[8..12] != b"WEBP" {
        return None;
    }
    let le24 = |at: usize| -> Option<u32> {
        let b = data.get(at..at + 3)?;
        Some(u32::from(b[0]) | (u32::from(b[1]) << 8) | (u32::from(b[2]) << 16))
    };
    match &data[12..16] {
        // Lossless: 0x2F, then 14 bits of width-1 and 14 of height-1.
        b"VP8L" => {
            let bits = u32::from_le_bytes(data.get(21..25)?.try_into().ok()?);
            Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
        }
        // Lossy: the frame tag, the 9D 01 2A start code, then two 14-bit sizes.
        b"VP8 " if data.get(23..26)? == [0x9D, 0x01, 0x2A] => {
            let w = u16::from_le_bytes(data.get(26..28)?.try_into().ok()?) & 0x3FFF;
            let h = u16::from_le_bytes(data.get(28..30)?.try_into().ok()?) & 0x3FFF;
            (w > 0 && h > 0).then_some((u32::from(w), u32::from(h)))
        }
        // Extended: the 24-bit canvas size, stored as size-1.
        b"VP8X" => Some((le24(24)? + 1, le24(27)? + 1)),
        _ => None,
    }
}

/// Whether the chunk ends in the opening of a `PREFIX` sequence — a read can
/// split it anywhere, and the next chunk's bytes complete it.
fn ends_with_opener_prefix(bytes: &[u8]) -> bool {
    (1..=PREFIX.len().min(bytes.len())).any(|k| bytes.ends_with(&PREFIX[..k]))
}

#[cfg(test)]
pub(crate) const ONE_PX_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
    0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
    0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00,
    0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49,
    0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(extra: &str) -> Vec<u8> {
        let b64 = BASE64.encode(ONE_PX_PNG);
        format!("\x1b]1337;File=name={};inline=1:{}\x07", extra, b64).into_bytes()
    }

    fn sized() -> CellSize {
        CellSize {
            width: 16,
            height: 34,
            cols: 100,
            rows: 40,
        }
    }

    #[test]
    fn lifts_an_inline_png_and_passes_the_text_around_it() {
        let mut s = ItermImageSniffer::new();
        let chunk = [b"before\n".as_slice(), &frame("a.png"), b"after\n"].concat();
        let Sniffed::Segments(segs) = s.sniff(&chunk) else {
            panic!("expected segments");
        };
        assert!(matches!(&segs[0], Segment::Output(b) if b == b"before\n"));
        assert!(matches!(&segs[1], Segment::Image(img) if img.data == ONE_PX_PNG));
        // A 1×1 picture is one row, and that row is reserved for it.
        assert!(matches!(&segs[2], Segment::Output(b) if b == b"\r\nafter\n"));
        assert_eq!(segs.len(), 3);
    }

    #[test]
    fn the_row_reservation_follows_the_thumbnail_height() {
        // 3024×1964 at 16×34 cells is capped to 12 rows, and the reserve the
        // stream gets after the image is that same row count — checked on a
        // picture whose real size the span was given, since the one-pixel PNG
        // in `frame` is a single row by design.
        let span = Header::parse(b"inline=1").span(3024, 1964, sized());
        assert_eq!(span, (39, MAX_THUMBNAIL_ROWS));
        let mut s = ItermImageSniffer::new();
        s.set_cell(sized());
        let Sniffed::Segments(segs) = s.sniff(&frame("a.png")) else {
            panic!("expected segments");
        };
        let rows = match &segs[0] {
            Segment::Image(img) => img.rows,
            other => panic!("expected image, got {other:?}"),
        };
        assert!(matches!(&segs[1], Segment::Output(b) if *b == b"\r\n".repeat(rows as usize)));
    }

    #[test]
    fn caps_a_retina_screenshot_to_a_dozen_rows() {
        let header = Header::parse(b"inline=1");
        let (cols, rows) = header.span(3024, 1964, sized());
        assert_eq!(rows, MAX_THUMBNAIL_ROWS);
        assert_eq!(cols, 39, "aspect ratio kept: 189 * 12 / 58 ≈ 39");
    }

    #[test]
    fn an_explicit_cell_size_is_honoured_within_the_thumbnail_cap() {
        let header = Header::parse(b"inline=1;width=20");
        let (cols, rows) = header.span(3024, 1964, sized());
        assert_eq!(cols, 20);
        // 20 cells wide at 16×34 keeps the 3024:1964 aspect: 20*1964/3024*16/34.
        assert_eq!(rows, 6);
        let header = Header::parse(b"inline=1;width=10;height=4");
        assert_eq!(header.span(3024, 1964, sized()), (10, 4));
        // A sender asking for more than a thumbnail gets a thumbnail: a
        // full-screen TUI's `height=100%` on a 40-row pane is still 12.
        for args in [b"inline=1;height=100%".as_slice(), b"inline=1;height=50".as_slice()] {
            let (cols, rows) = Header::parse(args).span(3024, 1964, sized());
            assert_eq!(rows, MAX_THUMBNAIL_ROWS, "{args:?}");
            assert_eq!(cols, 39, "{args:?}");
        }
    }

    #[test]
    fn a_wide_picture_is_narrowed_to_the_pane() {
        // A 3024×200 strip at 16×34 cells wants 189 columns in a 100-column
        // pane; the height cap alone would leave 89 columns painted off-screen.
        let (cols, rows) = Header::parse(b"inline=1").span(3024, 200, sized());
        assert_eq!(cols, 100);
        assert_eq!(rows, 3, "aspect kept while fitting the width");
    }

    #[test]
    fn a_pixel_or_percentage_size_is_measured_against_the_cell_and_the_grid() {
        let header = Header::parse(b"inline=1;width=160px");
        assert_eq!(header.span(3024, 1964, sized()).0, 10);
        // 50% of a 40-row pane is 20 rows, capped to the thumbnail height.
        let header = Header::parse(b"inline=1;height=50%");
        assert_eq!(header.span(3024, 1964, sized()).1, MAX_THUMBNAIL_ROWS);
        // With no grid size to take a percentage of, the source decides.
        let header = Header::parse(b"inline=1;height=50%");
        assert_eq!(header.span(3024, 1964, CellSize::default()).1, 12);
    }

    #[test]
    fn jpeg_gif_and_webp_dimensions_are_read_from_their_headers() {
        // A baseline JPEG: SOI, an APP0 segment, then SOF0 with a 800×600 frame.
        let jpeg = [
            &[0xFF, 0xD8][..],
            &[0xFF, 0xE0, 0x00, 0x10],
            &[0u8; 14],
            &[0xFF, 0xC0, 0x00, 0x11, 0x08, 0x02, 0x58, 0x03, 0x20],
            &[0u8; 9],
        ]
        .concat();
        assert_eq!(image_dimensions(&jpeg), Some((800, 600)));
        let gif = [b"GIF89a".as_slice(), &[0x40, 0x01, 0xF0, 0x00]].concat();
        assert_eq!(image_dimensions(&gif), Some((320, 240)));
        // Lossless WebP: signature byte then 14-bit (width-1, height-1).
        let mut webp = [
            b"RIFF".as_slice(),
            &[0, 0, 0, 0],
            b"WEBP",
            b"VP8L",
            &[4, 0, 0, 0],
        ]
        .concat();
        webp.push(0x2F);
        webp.extend_from_slice(&(127u32 | (63u32 << 14)).to_le_bytes());
        webp.extend_from_slice(&[0; 6]);
        assert_eq!(image_dimensions(&webp), Some((128, 64)));
        // Nothing recognisable: unknown, not a guess.
        assert_eq!(image_dimensions(b"not an image"), None);
    }

    #[test]
    fn a_sequence_split_across_reads_still_lands() {
        let mut s = ItermImageSniffer::new();
        let chunk = frame("a.png");
        let mut images = 0;
        for part in chunk.chunks(7) {
            if let Sniffed::Segments(segs) = s.sniff(part) {
                images += segs
                    .iter()
                    .filter(|seg| matches!(seg, Segment::Image(_)))
                    .count();
            }
        }
        assert_eq!(images, 1);
    }

    #[test]
    fn foreign_osc_sequences_pass_through_untouched_at_every_split() {
        let bytes = b"\x1b]1337;SetMark\x07\x1b]0;title\x07x";
        for cut in 0..=bytes.len() {
            let mut s = ItermImageSniffer::new();
            let mut seen = Vec::new();
            for part in [&bytes[..cut], &bytes[cut..]] {
                match s.sniff(part) {
                    Sniffed::Plain(b) => seen.extend_from_slice(b),
                    Sniffed::Segments(segs) => {
                        for seg in segs {
                            match seg {
                                Segment::Output(b) => seen.extend(b),
                                other => panic!("unexpected {other:?}"),
                            }
                        }
                    }
                }
            }
            assert_eq!(seen, bytes, "split at {cut}");
        }
    }

    #[test]
    fn a_file_without_inline_is_swallowed_not_displayed() {
        let mut s = ItermImageSniffer::new();
        let b64 = BASE64.encode(ONE_PX_PNG);
        let chunk = format!("\x1b]1337;File=name=a.png:{}\x07", b64).into_bytes();
        let Sniffed::Segments(segs) = s.sniff(&chunk) else {
            panic!("a matched opener takes the slow path");
        };
        assert!(segs.is_empty());
    }

    /// Every image helper: concatenate a sniff's segments into what reached the
    /// client, counting frames.
    fn sniff_all(s: &mut ItermImageSniffer, bytes: &[u8]) -> (Vec<u8>, usize) {
        let Sniffed::Segments(segs) = s.sniff(bytes) else {
            panic!("an opener takes the slow path");
        };
        let mut out = Vec::new();
        let mut frames = 0;
        for seg in segs {
            match seg {
                Segment::Output(b) => out.extend_from_slice(&b),
                Segment::Reply(_) => {}
                Segment::Image(_) => frames += 1,
            }
        }
        (out, frames)
    }

    #[test]
    fn a_second_escape_keeps_the_opener_and_the_picture() {
        const ESC: char = '\u{1b}';
        let mut s = ItermImageSniffer::new();
        let b64 = BASE64.encode(ONE_PX_PNG);
        let chunk = format!("{ESC}{ESC}]1337;File=inline=1:{b64}\u{7}").into_bytes();
        // The first ESC is literal output; the second opens our sequence, and
        // the picture must survive. A sender that ends a byte run with ESC and
        // starts the next one with another hits the same state.
        let (out, frames) = sniff_all(&mut s, &chunk);
        assert_eq!(out.first(), Some(&0x1b), "{out:?}");
        assert!(!out[1..].contains(&0x1b), "one literal ESC, no leftover: {out:?}");
        assert_eq!(frames, 1);

        // Split between the two escapes: the held one is flushed by the next
        // read, which then has to open the sequence itself.
        let mut s = ItermImageSniffer::new();
        let (out, frames) = sniff_all(&mut s, format!("{ESC}").as_bytes());
        assert!(out.is_empty(), "the opener is held, not emitted");
        assert_eq!(frames, 0);
        let (out, frames) = sniff_all(
            &mut s,
            format!("{ESC}]1337;File=inline=1:{b64}\u{7}").as_bytes(),
        );
        assert_eq!(out.first(), Some(&0x1b), "{out:?}");
        assert!(!out[1..].contains(&0x1b), "one literal ESC, no leftover: {out:?}");
        assert_eq!(frames, 1);
    }

    #[test]
    fn an_empty_payload_makes_no_frame() {
        let mut s = ItermImageSniffer::new();
        let Sniffed::Segments(segs) = s.sniff(b"\x1b]1337;File=inline=1:\x07") else {
            panic!("expected the slow path");
        };
        assert!(segs.is_empty());
    }

    #[test]
    fn a_report_cell_size_query_is_answered_the_iterm2_way() {
        let mut s = ItermImageSniffer::new();
        s.set_cell(sized());
        // iTerm2 answers height;width, and a sender measures its own grid with it.
        for terminator in [b"\x07".as_slice(), b"\x1b\\"] {
            let query = [b"\x1b]1337;ReportCellSize".as_slice(), terminator].concat();
            match s.sniff(&query) {
                Sniffed::Segments(segs) => {
                    assert_eq!(segs.len(), 1, "the query itself is not output");
                    assert!(
                        matches!(&segs[0], Segment::Reply(r) if r == b"\x1b]1337;ReportCellSize=34;16\x1b\\"),
                        "{segs:?}"
                    );
                }
                Sniffed::Plain(_) => panic!("a query is ours"),
            }
        }
    }

    #[test]
    fn a_report_cell_size_query_split_across_reads_is_still_answered() {
        let mut s = ItermImageSniffer::new();
        s.set_cell(sized());
        let query = b"\x1b]1337;ReportCellSize\x07";
        let mut replies = Vec::new();
        for part in query.chunks(3) {
            if let Sniffed::Segments(segs) = s.sniff(part) {
                replies.extend(segs.into_iter().filter_map(|seg| match seg {
                    Segment::Reply(r) => Some(r),
                    _ => None,
                }));
            }
        }
        assert_eq!(replies.len(), 1);
    }

    #[test]
    fn a_query_with_no_cell_metrics_yet_gets_no_answer() {
        let mut s = ItermImageSniffer::new();
        match s.sniff(b"\x1b]1337;ReportCellSize\x07") {
            Sniffed::Segments(segs) => assert!(
                segs.iter().all(|seg| !matches!(seg, Segment::Reply(_))),
                "nothing to measure with, so nothing to claim"
            ),
            Sniffed::Plain(_) => panic!("the query is ours"),
        }
    }

    #[test]
    fn a_long_foreign_1337_subcommand_is_not_swallowed_by_our_caps() {
        // A clipboard write can carry kilobytes of base64; the arg and payload
        // caps exist for `File=` only, and a foreign subcommand must never hit
        // them. It stops being buffered the moment it stops being a prefix.
        let mut s = ItermImageSniffer::new();
        let body = "C".to_string() + &"A".repeat(10_000);
        let bytes = format!("\x1b]1337;{body}\x07").into_bytes();
        let mut seen = Vec::new();
        for cut in [&bytes[..7], &bytes[7..]] {
            match s.sniff(cut) {
                Sniffed::Plain(b) => seen.extend_from_slice(b),
                Sniffed::Segments(segs) => {
                    for seg in segs {
                        match seg {
                            Segment::Output(b) => seen.extend(b),
                            other => panic!("unexpected {other:?}"),
                        }
                    }
                }
            }
        }
        assert_eq!(seen, bytes);
    }

    #[test]
    fn a_foreign_1337_subcommand_reaches_the_client_whole() {
        // A body with a colon in it (clipboard writes carry base64) is not ours
        // and must pass through complete, terminator included.
        let mut s = ItermImageSniffer::new();
        let bytes = b"\x1b]1337;CopyToClipboard=:aGk=\x07";
        match s.sniff(bytes) {
            Sniffed::Plain(b) => assert_eq!(b, bytes),
            Sniffed::Segments(segs) => {
                let flat: Vec<u8> = segs
                    .into_iter()
                    .flat_map(|seg| match seg {
                        Segment::Output(b) => b,
                        other => panic!("unexpected {other:?}"),
                    })
                    .collect();
                assert_eq!(flat, bytes);
            }
        }
    }

    #[test]
    fn every_image_gets_its_own_id_clear_of_the_kitty_id_space() {
        let mut s = ItermImageSniffer::new();
        let mut ids = Vec::new();
        for _ in 0..12 {
            let Sniffed::Segments(segs) = s.sniff(&frame("a.png")) else {
                panic!("expected segments");
            };
            for seg in segs {
                match seg {
                    Segment::Image(img) => ids.push(img.id),
                    _ => {}
                }
            }
        }
        assert_eq!(ids.len(), 12, "a redrawing sender keeps its pictures");
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len());
        assert!(ids.iter().all(|&id| id >= INLINE_ID_BASE));
    }
}
