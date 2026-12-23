//! Clipboard content and its conversion to and from the Windows formats.
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId as Id, ClipboardFormatName, FormatDataResponse, OwnedFormatDataResponse,
};
use ironrdp_cliprdr_format::{bitmap, html};
use std::path::PathBuf;

/// The id this client announces HTML under, from the range Windows gives registered formats.
const HTML: Id = Id(0xC0BC);

/// What the local clipboard holds, or what was copied in a session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clip {
    pub text: Option<String>,
    pub html: Option<String>,
    pub png: Option<Vec<u8>>,
    pub files: Vec<PathBuf>,
}

/// The formats a session is told it can ask for. Files are announced separately.
pub fn announced(clip: &Clip) -> Vec<ClipboardFormat> {
    let mut formats = Vec::new();
    if clip.text.is_some() {
        formats.push(ClipboardFormat::new(Id::CF_UNICODETEXT));
    }
    if clip.html.is_some() {
        formats.push(ClipboardFormat::new(HTML).with_name(ClipboardFormatName::HTML));
    }
    if clip.png.is_some() {
        formats.extend([ClipboardFormat::new(Id::CF_DIB), ClipboardFormat::new(Id::CF_DIBV5)]);
    }
    formats
}

pub fn encode(clip: &Clip, format: Id) -> Option<OwnedFormatDataResponse> {
    let data = match format {
        Id::CF_UNICODETEXT => {
            return Some(FormatDataResponse::new_unicode_string(&to_windows(clip.text.as_deref()?)));
        }
        HTML => html::plain_html_to_cf_html(clip.html.as_deref()?).into_bytes(),
        Id::CF_DIB => bitmap::png_to_cf_dib(clip.png.as_deref()?).ok()?,
        Id::CF_DIBV5 => bitmap::png_to_cf_dibv5(clip.png.as_deref()?).ok()?,
        _ => return None,
    };
    Some(FormatDataResponse::new_data(data))
}

pub fn decode_text(data: &[u8]) -> Option<String> {
    let text = FormatDataResponse::new_data(data).to_unicode_string().ok()?;
    Some(text.replace("\r\n", "\n"))
}

pub fn decode_html(data: &[u8]) -> Option<String> {
    html::cf_html_to_plain_html(data).ok().map(Into::into)
}

pub fn decode_image(format: Id, data: &[u8]) -> Option<Vec<u8>> {
    match format {
        Id::CF_DIBV5 => bitmap::dibv5_to_png(data).ok(),
        _ => bitmap::dib_to_png(data).ok(),
    }
}

/// Windows ends lines with CR LF.
fn to_windows(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

#[test]
fn text_and_html_survive_the_round_trip() {
    let clip = Clip { text: Some("one\ntwo ✓".into()), html: Some("<b>bold</b>".into()), ..Clip::default() };
    let text = encode(&clip, Id::CF_UNICODETEXT).unwrap();
    assert_eq!(text.to_unicode_string().unwrap(), "one\r\ntwo ✓");
    assert_eq!(decode_text(text.data()), clip.text);
    assert_eq!(decode_html(encode(&clip, HTML).unwrap().data()), clip.html);
    assert_eq!(announced(&clip).len(), 2);
}

#[test]
fn only_what_was_copied_is_offered() {
    assert!(announced(&Clip::default()).is_empty());
    assert!(encode(&Clip::default(), Id::CF_UNICODETEXT).is_none());
}
