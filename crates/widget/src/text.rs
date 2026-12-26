//! 글자를 모양(`Mask`)으로 바꾼다. 줄바꿈, 말줄임, 글꼴 대체는 DirectWrite가 하고 색은 `canvas`가 칠한다.

use crate::canvas::{Area, Mask};
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use windows::Win32::Graphics::DirectWrite::*;
use windows_core::{BOOL, HSTRING, IUnknown, IUnknownImpl, Ref, Result, implement, w};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Font {
    size: f32,
    weight: i32,
    icon: bool,
    strike: bool,
    wrap: bool,
}

impl Font {
    pub const fn new(size: f32) -> Self {
        Self { size, weight: 400, icon: false, strike: false, wrap: false }
    }

    /// Windows에 들어 있는 기호 글꼴.
    pub const fn icon(size: f32) -> Self {
        Self { icon: true, ..Self::new(size) }
    }

    pub const fn semibold(self) -> Self {
        Self { weight: 600, ..self }
    }

    pub const fn bold(self) -> Self {
        Self { weight: 700, ..self }
    }

    pub const fn strike(self, strike: bool) -> Self {
        Self { strike, ..self }
    }

    /// 자리가 모자라면 자르지 않고 줄을 바꾼다.
    pub const fn wrap(self) -> Self {
        Self { wrap: true, ..self }
    }
}

/// 자리를 잡고 모양까지 만든 글자. `area`는 모양이 놓일 자리로, 글자 상자의 왼쪽 위에서 잰다.
#[derive(Debug, PartialEq, Eq)]
pub struct Text {
    pub w: i32,
    pub h: i32,
    pub area: Area,
    pub mask: Rc<Mask>,
    /// 자리가 모자라 뒤를 잘랐는지
    pub cut: bool,
}

#[derive(PartialEq, Eq, Hash)]
struct Key {
    text: Box<str>,
    size: u32,
    weight: i32,
    flags: [bool; 3],
    limit: i32,
}

/// 자르지 않는 글자의 폭. DirectWrite가 받는 값이면 된다.
const UNLIMITED: i32 = 100_000;

/// 글자 크기에 대한 줄 높이. 글꼴마다 다른 값을 쓰면 설치된 글꼴에 따라 화면 배치가 달라진다.
pub const LINE: f32 = 1.33;

/// 굵기마다 나뉜 것과 한 파일에 든 것. 어느 쪽이든 하나만 있으면 된다.
const PRETENDARD: [&str; 2] = ["Pretendard", "Pretendard Variable"];

pub struct Fonts {
    factory: IDWriteFactory2,
    /// 만들 때 설치되어 있던 글꼴
    installed: Option<IDWriteFontCollection>,
    ui: HSTRING,
    /// 줄 위쪽에서 글자 밑줄까지 (글자 크기에 대한 비율).
    baseline: f32,
    icons: HSTRING,
    formats: HashMap<(u32, i32, [bool; 3]), IDWriteTextFormat>,
    cache: HashMap<Key, (Rc<Text>, u32)>,
    round: u32,
}

impl Fonts {
    pub fn new() -> Result<Self> {
        unsafe {
            let factory: IDWriteFactory2 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut installed = None;
            // 방금 설치한 글꼴도 찾는다.
            factory.GetSystemFontCollection(&mut installed, true)?;
            let family = |name: &str| -> Option<IDWriteFontFamily> {
                let (mut index, mut exists) = (0, BOOL(0));
                let fonts = installed.as_ref()?;
                fonts.FindFamilyName(&HSTRING::from(name), &mut index, &mut exists).ok()?;
                if exists.as_bool() { fonts.GetFontFamily(index).ok() } else { None }
            };
            // 앞에서부터 설치된 것을 쓴다. 없는 한글은 DirectWrite가 맑은 고딕으로 채운다.
            let first = |names: &[&'static str]| names.iter().find_map(|name| Some((*name, family(name)?)));
            let (ui, chosen) = first(&[PRETENDARD[0], PRETENDARD[1], "Segoe UI Variable Text"])
                .map_or(("Segoe UI", family("Segoe UI")), |(name, family)| (name, Some(family)));
            let icons = first(&["Segoe Fluent Icons"]).map_or("Segoe MDL2 Assets", |(name, _)| name);
            let baseline = chosen.and_then(|family| centered_baseline(&family).ok()).unwrap_or(1.079);
            Ok(Self {
                factory,
                ui: ui.into(),
                installed,
                baseline,
                icons: icons.into(),
                formats: HashMap::new(),
                cache: HashMap::new(),
                round: 0,
            })
        }
    }

    /// 프리텐다드로 적고 있는지.
    pub fn has_pretendard(&self) -> bool {
        PRETENDARD.iter().any(|name| self.ui == *name)
    }

    /// 본문 글꼴의 이름. 입력 칸도 같은 글꼴로 만든다.
    pub fn family(&self) -> &HSTRING {
        &self.ui
    }

    /// 지금까지 그린 글자
    #[cfg(test)]
    pub fn drawn(&self) -> impl Iterator<Item = &str> {
        self.cache.keys().map(|key| &*key.text)
    }

    /// 화면을 한 번 새로 만들 때마다 부른다. 남은 시간처럼 지나간 글자를 오래 붙잡지 않는다.
    pub fn next_round(&mut self) {
        self.round += 1;
        if self.cache.len() > 600 {
            let round = self.round;
            self.cache.retain(|_, (_, used)| *used + 2 >= round);
        }
    }

    /// `scale`은 화면 배율, `limit`은 글자에 쓸 수 있는 폭(화소)이다.
    pub fn text(&mut self, text: &str, font: Font, scale: f32, limit: Option<i32>) -> Rc<Text> {
        let size = (font.size * scale).to_bits();
        let flags = [font.icon, font.wrap, font.strike];
        let key = Key { text: text.into(), size, weight: font.weight, flags, limit: limit.unwrap_or(UNLIMITED).max(1) };
        if let Some((text, used)) = self.cache.get_mut(&key) {
            *used = self.round;
            return text.clone();
        }
        // 글꼴을 읽지 못해도 위젯은 떠 있어야 한다.
        let made = self.shape(&key).unwrap_or_else(|_| {
            let mask = Rc::new(Mask { w: 0, h: 0, alpha: Vec::new() });
            Text { w: 0, h: (font.size * scale) as i32, area: Area::default(), mask, cut: false }
        });
        let made = Rc::new(made);
        self.cache.insert(key, (made.clone(), self.round));
        made
    }

    fn format(&mut self, key: &Key) -> Result<IDWriteTextFormat> {
        let id = (key.size, key.weight, key.flags);
        if let Some(format) = self.formats.get(&id) {
            return Ok(format.clone());
        }
        let [icon, wrap, _] = key.flags;
        let family = if icon { &self.icons } else { &self.ui };
        let format = unsafe {
            let format = self.factory.CreateTextFormat(
                family,
                self.installed.as_ref(),
                DWRITE_FONT_WEIGHT(key.weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                f32::from_bits(key.size),
                w!("ko-kr"),
            )?;
            if !icon {
                let size = f32::from_bits(key.size);
                format.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, size * LINE, size * self.baseline)?;
            }
            if !wrap {
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let end = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                format.SetTrimming(&end, &self.factory.CreateEllipsisTrimmingSign(&format)?)?;
            }
            format
        };
        self.formats.insert(id, format.clone());
        Ok(format)
    }

    fn shape(&mut self, key: &Key) -> Result<Text> {
        let format = self.format(key)?;
        let units: Vec<u16> = key.text.encode_utf16().collect();
        unsafe {
            let limit = key.limit as f32;
            let layout = self.factory.CreateTextLayout(&units, &format, limit, limit)?;
            if key.flags[2] {
                let all = DWRITE_TEXT_RANGE { startPosition: 0, length: units.len() as u32 };
                layout.SetStrikethrough(true, all)?;
            }
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            let h = metrics.height.round() as i32;
            if metrics.width > limit + 1.0 {
                // 말줄임표도 들어가지 않는 자리
                let mask = Rc::new(Mask { w: 0, h: 0, alpha: Vec::new() });
                return Ok(Text { w: 0, h, area: Area::default(), mask, cut: true });
            }
            // 줄을 바꾸는 글자는 자르지 않으므로 한 줄짜리만 본다.
            let mut line = [DWRITE_LINE_METRICS::default()];
            let cut = layout.GetLineMetrics(Some(&mut line), &mut 0).is_ok() && line[0].isTrimmed.as_bool();
            let parts = Parts::default();
            let collector: IDWriteTextRenderer =
                Collector { factory: self.factory.clone(), parts: parts.clone() }.into();
            layout.Draw(None, &collector, 0.0, 0.0)?;
            let (area, mask) = join(&parts.lock().unwrap());
            Ok(Text { w: metrics.width.ceil() as i32, h, area, mask: Rc::new(mask), cut })
        }
    }
}

/// 글자가 줄 높이의 한가운데에 오는 밑줄 자리.
fn centered_baseline(family: &IDWriteFontFamily) -> Result<f32> {
    let mut m = DWRITE_FONT_METRICS::default();
    unsafe {
        family
            .GetFirstMatchingFont(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL)?
            .GetMetrics(&mut m);
    }
    let em = f32::from(m.designUnitsPerEm);
    let (ascent, descent) = (f32::from(m.ascent) / em, f32::from(m.descent) / em);
    Ok(ascent + (LINE - ascent - descent) / 2.0)
}

type Part = (Area, Vec<u8>);
/// COM 객체는 스레드를 넘나들 수 있어야 해서 잠금을 쓴다. 실제로는 한 스레드에서만 부른다.
type Parts = Arc<Mutex<Vec<Part>>>;

fn join(parts: &[Part]) -> (Area, Mask) {
    let area = parts.iter().fold(Area::default(), |all, (area, _)| all.union(*area));
    let mut alpha = vec![0; (area.w * area.h) as usize];
    for (part, values) in parts {
        for (row, line) in values.chunks_exact(part.w as usize).enumerate() {
            let start = (part.y - area.y + row as i32) * area.w + part.x - area.x;
            for (to, from) in alpha[start as usize..].iter_mut().zip(line) {
                *to = (*to).max(*from);
            }
        }
    }
    (area, Mask { w: area.w, h: area.h, alpha })
}

/// DirectWrite가 자리를 잡은 글자 조각을 받아 모양을 모은다.
#[implement(IDWriteTextRenderer)]
struct Collector {
    factory: IDWriteFactory2,
    parts: Parts,
}

impl IDWritePixelSnapping_Impl for Collector_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const c_void) -> Result<BOOL> {
        Ok(BOOL(0))
    }

    fn GetCurrentTransform(&self, _: *const c_void, transform: *mut DWRITE_MATRIX) -> Result<()> {
        unsafe { *transform = DWRITE_MATRIX { m11: 1.0, m22: 1.0, ..Default::default() } };
        Ok(())
    }

    fn GetPixelsPerDip(&self, _: *const c_void) -> Result<f32> {
        Ok(1.0)
    }
}

impl IDWriteTextRenderer_Impl for Collector_Impl {
    fn DrawGlyphRun(
        &self,
        _: *const c_void,
        x: f32,
        y: f32,
        measuring: DWRITE_MEASURING_MODE,
        run: *const DWRITE_GLYPH_RUN,
        _: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        unsafe {
            let analysis = self.factory.CreateGlyphRunAnalysis(
                run,
                None,
                DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                measuring,
                DWRITE_GRID_FIT_MODE_DEFAULT,
                DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE,
                x,
                y,
            )?;
            let bounds = analysis.GetAlphaTextureBounds(DWRITE_TEXTURE_ALIASED_1x1)?;
            let area = Area::new(bounds.left, bounds.top, bounds.right - bounds.left, bounds.bottom - bounds.top);
            if !area.is_empty() {
                let mut alpha = vec![0; (area.w * area.h) as usize];
                analysis.CreateAlphaTexture(DWRITE_TEXTURE_ALIASED_1x1, &bounds, &mut alpha)?;
                self.parts.lock().unwrap().push((area, alpha));
            }
        }
        Ok(())
    }

    fn DrawUnderline(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_UNDERLINE,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }

    fn DrawStrikethrough(
        &self,
        _: *const c_void,
        x: f32,
        y: f32,
        line: *const DWRITE_STRIKETHROUGH,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        let line = unsafe { &*line };
        let height = line.thickness.round().max(1.0) as i32;
        let area = Area::new(x.floor() as i32, (y + line.offset).round() as i32, line.width.ceil() as i32, height);
        if !area.is_empty() {
            self.parts.lock().unwrap().push((area, vec![255; (area.w * area.h) as usize]));
        }
        Ok(())
    }

    fn DrawInlineObject(
        &self,
        context: *const c_void,
        x: f32,
        y: f32,
        object: Ref<IDWriteInlineObject>,
        sideways: BOOL,
        backwards: BOOL,
        effect: Ref<IUnknown>,
    ) -> Result<()> {
        // 말줄임표는 자기를 그려 달라고 되돌려 부른다.
        let this: IDWriteTextRenderer = self.to_interface();
        let object = object.ok()?;
        unsafe { object.Draw(Some(context), &this, x, y, sideways.as_bool(), backwards.as_bool(), effect.as_ref()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 글자의_자리와_모양() {
        let mut fonts = Fonts::new().unwrap();
        let font = Font::new(13.0);
        let short = fonts.text("숙제", font, 1.0, None);
        let long = fonts.text("숙제 위젯 1/3", font, 1.0, None);
        assert!(short.w > 10 && long.w > short.w && short.h == long.h && (14..=20).contains(&short.h));
        for text in [&short, &long] {
            assert_eq!(text.mask.alpha.len(), (text.mask.w * text.mask.h) as usize);
            assert!(text.mask.alpha.iter().any(|a| *a > 200));
            assert!(text.area.x >= -1 && text.area.right() <= text.w + 2 && text.area.bottom() <= text.h + 2);
        }
        let large = fonts.text("숙제", font, 1.5, None);
        assert!((large.w - short.w * 3 / 2).abs() <= 3);
        // 같은 글자는 다시 만들지 않는다.
        assert!(Rc::ptr_eq(&short, &fonts.text("숙제", font, 1.0, None)));
        assert!(fonts.text("숙제", font.bold(), 1.0, None).mask != short.mask);
    }

    #[test]
    fn 넘치면_줄이거나_줄을_바꾼다() {
        let mut fonts = Fonts::new().unwrap();
        let font = Font::new(13.0);
        let name = "아주 긴 이름을 가진 숙제라서 한 줄에 다 들어가지 않습니다";
        let full = fonts.text(name, font, 1.0, None);
        let cut = fonts.text(name, font, 1.0, Some(100));
        assert!(cut.w <= 100 && cut.w > 80 && cut.h == full.h && full.w > 250);
        assert_eq!((full.cut, cut.cut, fonts.text(name, font, 1.0, Some(full.w)).cut), (false, true, false));
        // 말줄임표도 그린다.
        assert!(cut.area.right() > 85);
        let wrapped = fonts.text(name, font.wrap(), 1.0, Some(100));
        // 줄 높이는 소수라서 여러 줄을 합치면 반올림이 조금 다르다.
        assert!(wrapped.w <= 100 && wrapped.h >= full.h * 3 - 2 && !wrapped.cut);
        assert!((fonts.text("첫 줄\n둘째 줄", font.wrap(), 1.0, None).h - full.h * 2).abs() <= 1);
        assert_eq!(fonts.text("", font, 1.0, None).w, 0);
        for limit in [-5, 0, 3] {
            assert_eq!((fonts.text(name, font, 1.0, Some(limit)).w, full.h), (0, 17));
        }
        // 띄어쓰기 없이 긴 주소도 사라지지 않고 줄을 바꾼다. 앞뒤의 글도 남는다.
        let url = format!("자세한 내용은 https://example.com/{} 에서 보세요", "long-path".repeat(6));
        let wrapped = fonts.text(&url, font.wrap(), 1.0, Some(100));
        assert!(
            (80..=100).contains(&wrapped.w) && wrapped.h >= full.h * 5 && wrapped.area.h > full.h * 4,
            "{wrapped:?}"
        );
    }

    #[test]
    fn 취소선은_글자를_가로지른다() {
        let mut fonts = Fonts::new().unwrap();
        let line = fonts.text("숙제", Font::new(20.0).strike(true), 1.0, None);
        let full =
            line.mask.alpha.chunks_exact(line.mask.w as usize).filter(|row| row.iter().all(|a| *a == 255)).count();
        assert!((1..=2).contains(&full));
        // 폭이 없는 글자만 있어도 멈추지 않는다.
        for text in ["", " ", "\u{200B}", "\n", "\u{200D}\u{FEFF}"] {
            fonts.text(text, Font::new(20.0).strike(true), 1.0, None);
        }
        let mark = fonts.text("\u{E73E}", Font::icon(10.0).bold(), 1.0, None);
        assert!(mark.w >= 9 && mark.mask.alpha.iter().any(|a| *a > 128));
    }

    #[test]
    fn 오래된_글자를_버린다() {
        let mut fonts = Fonts::new().unwrap();
        for i in 0..650 {
            fonts.text(&i.to_string(), Font::new(10.0), 1.0, None);
        }
        for _ in 0..4 {
            fonts.text("7", Font::new(10.0), 1.0, None);
            fonts.next_round();
        }
        assert_eq!(fonts.cache.len(), 1);
    }
}
