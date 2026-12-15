//! 1205d:app — формулы LaTeX картинкой для нативного чата: вёрстка ratex (KaTeX на чистом Rust),
//! растр под масштаб окна, кэш по (tex, вид, цвет, масштаб).
use std::collections::HashMap;
use std::hash::Hash;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, LazyLock, Mutex};

use gpui::{
    AnyElement, App, Hsla, ImageSource, IntoElement, ParentElement, RenderImage, Rgba, SharedString, Styled, div, img,
    px,
};
use gpui_component::ActiveTheme as _;
use image::Frame;
use ratex_layout::{LayoutOptions, layout, to_display_list, validate_layout};
use ratex_render::{RenderOptions, render_to_png};
use ratex_types::{Color, DisplayList, MathStyle};
use smallvec::SmallVec;

use crate::ui::kit;

/// Поле вокруг формулы, px: без него сглаживание крайних глифов срезается.
const PAD: f32 = 1.;

type Key = (String, bool, [u8; 4]);

/// 1205d:app: потолок кэша; при потоковом ответе каждый префикс формулы — новый ключ.
const CACHE_MAX: usize = 256;

static LISTS: LazyLock<Mutex<HashMap<Key, Result<Arc<DisplayList>, String>>>> = LazyLock::new(Default::default);
static IMAGES: LazyLock<Mutex<HashMap<(Key, u32), Option<Arc<RenderImage>>>>> = LazyLock::new(Default::default);

/// Кегль формулы: выключная крупнее, как в прототипе (.c-math 21px).
fn em(display: bool) -> f32 {
    if display { kit::TEXT_HERO } else { kit::TEXT_LEAD }
}

/// Формула `tex`; display — выключная (на своей строке, по центру). Ошибка разбора — исходник моноширинно.
pub(crate) fn formula(tex: &str, display: bool, color: Hsla, cx: &App) -> AnyElement {
    let c = Rgba::from(color);
    let key: Key = (tex.to_string(), display, [c.r, c.g, c.b, c.a].map(|v| (v * 255.).round() as u8));
    let list = cached(&LISTS, key.clone(), || {
        catch_unwind(AssertUnwindSafe(|| typeset(tex, display, c))).unwrap_or_else(|_| Err("ratex: panic".into()))
    });
    let Ok(list) = list else {
        return div()
            .font_family(cx.theme().mono_font_family.clone())
            .text_color(color)
            .child(SharedString::from(tex.to_string()))
            .into_any_element();
    };
    let em = em(display);
    let (w, h) = (list.width as f32 * em + 2. * PAD, (list.height + list.depth) as f32 * em + 2. * PAD);
    // Custom, а не готовый Render: масштаб знает только окно, а у formula есть лишь &App.
    let image = img(ImageSource::Custom(Arc::new(move |window, _| {
        let scale = window.scale_factor();
        cached(&IMAGES, (key.clone(), scale.to_bits()), || {
            catch_unwind(AssertUnwindSafe(|| rasterize(&list, em, scale))).ok().flatten()
        })
        .map(Ok)
    })))
    .w(px(w))
    .h(px(h))
    .flex_shrink_0();
    match display {
        true => div().flex().justify_center().py(px(kit::GAP)).child(image).into_any_element(),
        false => image.into_any_element(),
    }
}

/// 1205d:app: значение из кэша или make() вне замка (вёрстка не держит замок, паника не отравляет его);
/// полный кэш сбрасывается целиком.
fn cached<K: Hash + Eq, V: Clone>(map: &Mutex<HashMap<K, V>>, key: K, make: impl FnOnce() -> V) -> V {
    let lock = || map.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = lock().get(&key) {
        return v.clone();
    }
    let v = make();
    let mut m = lock();
    if m.len() >= CACHE_MAX {
        m.clear();
    }
    m.insert(key, v.clone());
    v
}

fn typeset(tex: &str, display: bool, c: Rgba) -> Result<Arc<DisplayList>, String> {
    let ast = ratex_parser::parse(tex).map_err(|e| e.to_string())?;
    let style = if display { MathStyle::Display } else { MathStyle::Text };
    let opts = LayoutOptions::default().with_style(style).with_color(Color { r: c.r, g: c.g, b: c.b, a: c.a });
    let lbox = layout(&ast, &opts);
    validate_layout(&lbox)?;
    Ok(Arc::new(to_display_list(&lbox)))
}

fn rasterize(list: &DisplayList, em: f32, scale: f32) -> Option<Arc<RenderImage>> {
    let opts = RenderOptions {
        font_size: em,
        padding: PAD,
        background_color: Color { r: 0., g: 0., b: 0., a: 0. },
        font_dir: String::new(),
        device_pixel_ratio: scale,
    };
    let png = render_to_png(list, &opts).ok()?;
    let mut rgba = image::load_from_memory(&png).ok()?.into_rgba8();
    // RenderImage ждёт BGRA с прямой альфой, как в terminal/images.rs::decode.
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(SmallVec::from_elem(Frame::new(rgba), 1))))
}

/// Кусок markdown-текста: обычный текст или формула (без ограничителей).
#[derive(Debug, PartialEq)]
pub(crate) enum Piece {
    Text(String),
    Inline(String),
    Display(String),
}

/// Делит текст по `$…$`, `$$…$$`, `\(…\)`, `\[…\]`. Код в бэктиках и `\$` остаются текстом;
/// `$` открывает формулу, только если за ним не пробел, а закрывающий не после пробела и не перед цифрой
/// (правило pandoc: «$5 и $10» — цена, не формула).
pub(crate) fn split_math(text: &str) -> Vec<Piece> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let (mut i, mut start) = (0, 0);
    // Срезы берутся только на ASCII-ограничителях, поэтому всегда по границе символа.
    while i < b.len() {
        let found = match b[i] {
            b'\\' if b.get(i + 1) == Some(&b'(') => between(&text[i..], "\\(", "\\)").map(|(m, n)| (Piece::Inline(m), n)),
            b'\\' if b.get(i + 1) == Some(&b'[') => between(&text[i..], "\\[", "\\]").map(|(m, n)| (Piece::Display(m), n)),
            b'\\' => {
                i += 2;
                continue;
            }
            b'`' => {
                i = after_code(b, i);
                continue;
            }
            b'$' if b.get(i + 1) == Some(&b'$') => between(&text[i..], "$$", "$$").map(|(m, n)| (Piece::Display(m), n)),
            b'$' => inline_dollar(&text[i..]).map(|(m, n)| (Piece::Inline(m), n)),
            _ => None,
        };
        match found {
            Some((piece, len)) => {
                if start < i {
                    out.push(Piece::Text(text[start..i].to_string()));
                }
                out.push(piece);
                i += len;
                start = i;
            }
            None => i += 1,
        }
    }
    if start < text.len() {
        out.push(Piece::Text(text[start..].to_string()));
    }
    out
}

/// `s` начинается с `open`: непустое содержимое до `close` и длина всего куска.
fn between(s: &str, open: &str, close: &str) -> Option<(String, usize)> {
    let end = s[open.len()..].find(close)?;
    let inner = &s[open.len()..open.len() + end];
    (!inner.trim().is_empty()).then(|| (inner.to_string(), open.len() + end + close.len()))
}

/// `s` начинается с одиночного `$`; формула в пределах строки.
fn inline_dollar(s: &str) -> Option<(String, usize)> {
    let b = s.as_bytes();
    if b.get(1).is_none_or(|c| c.is_ascii_whitespace()) {
        return None;
    }
    for k in 2..b.len() {
        match b[k] {
            b'\n' => return None,
            b'$' if b[k - 1] != b'\\' && !b[k - 1].is_ascii_whitespace() && !b.get(k + 1).is_some_and(u8::is_ascii_digit) => {
                return Some((s[1..k].to_string(), k + 1));
            }
            _ => {}
        }
    }
    None
}

/// Позиция после кода, открытого серией бэктиков в `i` (закрывает серия той же длины); без пары — после серии.
fn after_code(b: &[u8], i: usize) -> usize {
    let run = |j: usize| b[j..].iter().take_while(|&&c| c == b'`').count();
    let n = run(i);
    let mut j = i + n;
    while j < b.len() {
        if b[j] == b'`' {
            let m = run(j);
            if m == n {
                return j + m;
            }
            j += m;
        } else {
            j += 1;
        }
    }
    i + n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Piece {
        Piece::Text(s.into())
    }
    fn inl(s: &str) -> Piece {
        Piece::Inline(s.into())
    }
    fn dsp(s: &str) -> Piece {
        Piece::Display(s.into())
    }

    #[test]
    fn split_cases() {
        let cases: Vec<(&str, Vec<Piece>)> = vec![
            ("просто текст", vec![t("просто текст")]),
            ("пусть $x^2$ и всё", vec![t("пусть "), inl("x^2"), t(" и всё")]),
            ("$$\\frac{a}{b}$$", vec![dsp("\\frac{a}{b}")]),
            ("\\(a\\) и \\[b\\]", vec![inl("a"), t(" и "), dsp("b")]),
            ("цена $5 и $10", vec![t("цена $5 и $10")]),
            ("\\$x\\$ не формула", vec![t("\\$x\\$ не формула")]),
            ("код `$x$` тут", vec![t("код `$x$` тут")]),
            ("```\n$$a$$\n```", vec![t("```\n$$a$$\n```")]),
            ("$ x $ и $a\nb$", vec![t("$ x $ и $a\nb$")]),
            ("длина $\\ell$ — $$\n\\sum_i a_i\n$$", vec![t("длина "), inl("\\ell"), t(" — "), dsp("\n\\sum_i a_i\n")]),
        ];
        for (src, want) in cases {
            assert_eq!(split_math(src), want, "{src:?}");
        }
    }

    #[test]
    fn cache_is_capped_and_survives_poison() {
        let map: Mutex<HashMap<usize, usize>> = Default::default();
        for k in 0..CACHE_MAX + 10 {
            assert_eq!(cached(&map, k, || k * 2), k * 2);
        }
        assert!(map.lock().unwrap().len() <= CACHE_MAX);
        let _ = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let _g = map.lock().unwrap();
            panic!("poison");
        }));
        assert_eq!(cached(&map, usize::MAX, || 3), 3);
    }

    #[test]
    fn renders_prototype_formulas() {
        for (tex, display) in [
            (r"\bar d = \frac{T}{2} + t_{\text{разбор}} \approx \frac{250}{2} + 8 = 133\ \text{мс}", true),
            (r"\sum_{i=1}^{n} x_i^2", true),
            (r"\alpha + \beta = \gamma_0", false),
        ] {
            let list = typeset(tex, display, Rgba { r: 1., g: 1., b: 1., a: 1. }).expect(tex);
            let image = rasterize(&list, em(display), 2.).expect(tex);
            let size = image.size(0);
            assert!(size.width.0 > 0 && size.height.0 > 0, "{tex}");
        }
        assert!(typeset(r"\frac{a", true, Rgba { r: 1., g: 1., b: 1., a: 1. }).is_err());
    }
}
