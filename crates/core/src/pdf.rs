//! The text of a PDF, for an agent that cannot read the PDF itself. A PDF comes from anyone, so each read has a limit
//! for the time and for the size of what it unpacks.

use lopdf::{Document, LoadOptions};
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

const TIME_LIMIT: Duration = Duration::from_secs(20);
/// The most that one part of the file can unpack to.
const UNPACK_LIMIT: usize = 64 * 1024 * 1024;
const TEXT_LIMIT: usize = 2_000_000;

fn load(bytes: &[u8]) -> Option<Document> {
    let document = Document::load_mem_with_options(bytes, LoadOptions::with_max_decompressed_size(UNPACK_LIMIT)).ok()?;
    // Without its password the text of a locked PDF is noise.
    (!document.is_encrypted()).then_some(document)
}

/// Runs a read on its own thread, because a broken PDF can crash the reader or hold it for minutes.
pub fn guarded<T: Send + 'static>(bytes: &[u8], read: impl FnOnce(Document) -> T + Send + 'static) -> Option<T> {
    let (sender, result) = channel();
    let bytes = bytes.to_vec();
    thread::spawn(move || sender.send(load(&bytes).map(read)));
    result.recv_timeout(TIME_LIMIT).ok().flatten()
}

/// The number of pages, or none when the PDF is broken or locked.
pub fn pages(bytes: &[u8]) -> Option<usize> {
    guarded(bytes, |document| document.get_pages().len()).filter(|count| *count > 0)
}

/// The text of the PDF, page by page, or none when there is no text, such as in a scan.
pub fn text(bytes: &[u8]) -> Option<String> {
    let text = guarded(bytes, |document| {
        let mut text = String::new();
        for page in document.get_pages().into_keys() {
            let parts = document.extract_text_chunks_with_limit(&[page], UNPACK_LIMIT);
            let words = parts.into_iter().flatten().collect::<String>();
            if !words.trim().is_empty() {
                text += &format!("--- Page {page} ---\n{}\n\n", words.trim());
            }
            if text.len() > TEXT_LIMIT {
                text += "(The rest of the PDF is left out.)\n";
                break;
            }
        }
        text
    })?;
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use lopdf::content::{Content, Operation};
    use lopdf::{Object, Stream, dictionary};

    /// A PDF with one page for each text. An empty text gives a page with no text, as a scan has.
    pub fn sample(texts: &[&str]) -> Vec<u8> {
        let mut document = Document::with_version("1.5");
        let above = document.new_object_id();
        let font = document.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding",
        });
        let resources = document.add_object(dictionary! { "Font" => dictionary! { "F1" => font } });
        let pages: Vec<Object> = texts
            .iter()
            .map(|text| {
                let mut operations = Vec::new();
                if !text.is_empty() {
                    operations.push(Operation::new("BT", vec![]));
                    operations.push(Operation::new("Tf", vec!["F1".into(), 24.into()]));
                    operations.push(Operation::new("Td", vec![72.into(), 700.into()]));
                    operations.push(Operation::new("Tj", vec![Object::string_literal(*text)]));
                    operations.push(Operation::new("ET", vec![]));
                }
                let content = document.add_object(Stream::new(dictionary! {}, Content { operations }.encode().unwrap()));
                document.add_object(dictionary! { "Type" => "Page", "Parent" => above, "Contents" => content }).into()
            })
            .collect();
        let count = pages.len() as i64;
        document.objects.insert(above, Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => pages, "Count" => count, "Resources" => resources,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        }));
        let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => above });
        document.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        document.save_to(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn a_pdf_gives_its_text_by_page() {
        let bytes = sample(&["Rent is 900 euros", "", "Signed in May"]);
        assert_eq!(pages(&bytes), Some(3));
        assert_eq!(text(&bytes).unwrap(), "--- Page 1 ---\nRent is 900 euros\n\n--- Page 3 ---\nSigned in May\n\n");
    }

    #[test]
    fn a_scan_and_a_broken_pdf_give_no_text() {
        assert_eq!(text(&sample(&["", ""])), None);
        assert_eq!((text(b"%PDF-1.4 not really"), pages(b"%PDF-1.4 not really")), (None, None));
    }
}
