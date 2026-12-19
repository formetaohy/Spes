use crate::{RuntimeEvent, ViewId};
use spes_locale::Locale;
use spes_text::SpellingIssue;
use spes_ui::SpellRequest;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use winit::event_loop::EventLoopProxy;

pub(crate) struct SpellWorker {
    sender: Sender<Job>,
}

struct Job {
    view: ViewId,
    request: SpellRequest,
}

impl SpellWorker {
    pub fn spawn(proxy: EventLoopProxy<RuntimeEvent>) -> Self {
        let (sender, receiver) = mpsc::channel::<Job>();
        thread::Builder::new()
            .name("spes-spelling".to_string())
            .spawn(move || worker_loop(receiver, proxy))
            .expect("the spelling worker starts");
        Self { sender }
    }

    pub fn submit(&self, view: ViewId, request: SpellRequest) {
        if self.sender.send(Job { view, request }).is_err() {
            panic!("the spelling worker accepts requests");
        }
    }
}

fn worker_loop(receiver: Receiver<Job>, proxy: EventLoopProxy<RuntimeEvent>) {
    while let Ok(first) = receiver.recv() {
        let mut pending = vec![first];
        while let Ok(job) = receiver.try_recv() {
            pending.push(job);
        }
        let mut latest: Vec<Job> = Vec::new();
        for job in pending {
            if let Some(existing) = latest.iter_mut().find(|existing| {
                existing.view == job.view && existing.request.node == job.request.node
            }) {
                *existing = job;
            } else {
                latest.push(job);
            }
        }
        for job in latest {
            let issues = check(&job.request.text, &job.request.locale);
            if proxy
                .send_event(RuntimeEvent::SpellChecked {
                    view: job.view,
                    node: job.request.node,
                    revision: job.request.revision,
                    issues,
                })
                .is_err()
            {
                return;
            }
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn utf16_boundaries(text: &str) -> Vec<usize> {
    let mut boundaries = Vec::with_capacity(text.len() + 1);
    for (byte, character) in text.char_indices() {
        for _ in 0..character.len_utf16() {
            boundaries.push(byte);
        }
    }
    boundaries.push(text.len());
    boundaries
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn utf16_range_to_bytes(
    boundaries: &[usize],
    start: usize,
    length: usize,
) -> Option<(usize, usize)> {
    let units = boundaries.len().checked_sub(1)?;
    let end = start.checked_add(length)?;
    if end > units {
        return None;
    }
    Some((boundaries[start], boundaries[end]))
}

#[cfg(target_os = "windows")]
mod imp {
    use super::{utf16_boundaries, utf16_range_to_bytes};
    use spes_locale::Locale;
    use spes_text::SpellingIssue;
    use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_OK};
    use windows::Win32::Globalization::{
        ISpellChecker, ISpellCheckerFactory, ISpellingError, SpellCheckerFactory,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, IEnumString,
    };
    use windows::core::{HSTRING, PWSTR};

    thread_local! {
        static COM_READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn init_com() {
        COM_READY.with(|ready| {
            if ready.get() {
                return;
            }
            let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            assert!(
                result.is_ok() || result == RPC_E_CHANGED_MODE,
                "the spelling thread initializes COM: {result:?}"
            );
            ready.set(true);
        });
    }

    fn read_strings(enumerator: &IEnumString, limit: usize) -> Vec<String> {
        let mut strings = Vec::new();
        while strings.len() < limit {
            let mut item = [PWSTR::null()];
            let mut fetched = 0u32;
            let result = unsafe { enumerator.Next(&mut item, Some(&mut fetched)) };
            if fetched == 0 || item[0].is_null() {
                break;
            }
            let value =
                unsafe { item[0].to_string() }.expect("a spell checker string is valid UTF-16");
            unsafe {
                CoTaskMemFree(Some(item[0].0 as *const core::ffi::c_void));
            }
            if !value.is_empty() {
                strings.push(value);
            }
            if result != S_OK {
                break;
            }
        }
        strings
    }

    fn choose_language(factory: &ISpellCheckerFactory, locale: &Locale) -> Option<String> {
        let languages = unsafe { factory.SupportedLanguages() }
            .map(|enumerator| read_strings(&enumerator, 4096))
            .unwrap_or_default();
        let tag = locale.as_str();
        if let Some(language) = languages
            .iter()
            .find(|language| language.eq_ignore_ascii_case(tag))
        {
            return Some(language.clone());
        }
        let primary = tag.split('-').next().unwrap_or(tag);
        languages
            .iter()
            .find(|language| {
                language
                    .split('-')
                    .next()
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(primary))
            })
            .cloned()
    }

    fn suggestions(checker: &ISpellChecker, word: &str) -> Vec<String> {
        let Ok(enumerator) = (unsafe { checker.Suggest(&HSTRING::from(word)) }) else {
            return Vec::new();
        };
        read_strings(&enumerator, 12)
    }

    pub(super) fn check(text: &str, locale: &Locale) -> Vec<SpellingIssue> {
        init_com();
        let Ok(factory) = (unsafe {
            CoCreateInstance::<_, ISpellCheckerFactory>(
                &SpellCheckerFactory,
                None,
                CLSCTX_INPROC_SERVER,
            )
        }) else {
            return Vec::new();
        };
        let Some(language) = choose_language(&factory, locale) else {
            return Vec::new();
        };
        let Ok(checker) = (unsafe { factory.CreateSpellChecker(&HSTRING::from(language)) }) else {
            return Vec::new();
        };
        let text_wide = HSTRING::from(text);
        let Ok(errors) = (unsafe { checker.Check(&text_wide) }) else {
            return Vec::new();
        };
        let boundaries = utf16_boundaries(text);
        let mut issues = Vec::new();
        loop {
            let mut error: Option<ISpellingError> = None;
            let result = unsafe { errors.Next(&mut error) };
            if result != S_OK {
                break;
            }
            let Some(error) = error else {
                break;
            };
            let start =
                unsafe { error.StartIndex() }.expect("a spelling error reports its start") as usize;
            let length =
                unsafe { error.Length() }.expect("a spelling error reports its length") as usize;
            let Some((start_byte, end_byte)) = utf16_range_to_bytes(&boundaries, start, length)
            else {
                continue;
            };
            let word = &text[start_byte..end_byte];
            issues.push(SpellingIssue::new(
                start_byte,
                end_byte,
                word,
                suggestions(&checker, word),
            ));
        }
        issues
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn spell_checker_reports_words_and_suggestions_when_supported() {
            let locale = Locale::en_us();
            let issues = check("Ths sentnce has errors.", &locale);
            let supported = unsafe {
                CoCreateInstance::<_, ISpellCheckerFactory>(
                    &SpellCheckerFactory,
                    None,
                    CLSCTX_INPROC_SERVER,
                )
            }
            .ok()
            .and_then(|factory| choose_language(&factory, &locale));
            if supported.is_none() {
                return;
            }
            assert!(!issues.is_empty());
            assert!(issues.iter().all(|issue| issue.start() < issue.end()));
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{utf16_boundaries, utf16_range_to_bytes};
    use objc2::rc::autoreleasepool;
    use objc2_app_kit::NSSpellChecker;
    use objc2_foundation::{NSNotFound, NSString};
    use spes_locale::Locale;
    use spes_text::SpellingIssue;

    pub(super) fn check(text: &str, locale: &Locale) -> Vec<SpellingIssue> {
        autoreleasepool(|_| {
            let checker = NSSpellChecker::sharedSpellChecker();
            let string = NSString::from_str(text);
            let language = NSString::from_str(locale.as_str());
            let boundaries = utf16_boundaries(text);
            let units = boundaries.len().saturating_sub(1);
            let mut issues = Vec::new();
            let mut offset = 0usize;
            while offset < units {
                let range = unsafe {
                    checker.checkSpellingOfString_startingAt_language_wrap_inSpellDocumentWithTag_wordCount(
                        &string,
                        offset as isize,
                        Some(&language),
                        false,
                        0,
                        std::ptr::null_mut(),
                    )
                };
                if range.location == NSNotFound as usize || range.length == 0 {
                    break;
                }
                let start = range.location;
                let length = range.length;
                if start < offset {
                    break;
                }
                let Some((start_byte, end_byte)) = utf16_range_to_bytes(&boundaries, start, length)
                else {
                    break;
                };
                let word = &text[start_byte..end_byte];
                let suggestions = checker
                    .guessesForWordRange_inString_language_inSpellDocumentWithTag(
                        range,
                        &string,
                        Some(&language),
                        0,
                    )
                    .map(|guesses| {
                        guesses
                            .iter()
                            .take(12)
                            .map(|guess| guess.to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                issues.push(SpellingIssue::new(start_byte, end_byte, word, suggestions));
                offset = start + length;
            }
            issues
        })
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod imp {
    use spes_locale::Locale;
    use spes_text::SpellingIssue;

    pub(super) fn check(_text: &str, _locale: &Locale) -> Vec<SpellingIssue> {
        Vec::new()
    }
}

fn check(text: &str, locale: &Locale) -> Vec<SpellingIssue> {
    imp::check(text, locale)
}

#[cfg(all(test, any(target_os = "windows", target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn converts_utf16_ranges_to_repaired_byte_offsets() {
        let text = "a😀b";
        let boundaries = utf16_boundaries(text);
        assert_eq!(utf16_range_to_bytes(&boundaries, 0, 1), Some((0, 1)));
        assert_eq!(utf16_range_to_bytes(&boundaries, 1, 2), Some((1, 5)));
        assert_eq!(utf16_range_to_bytes(&boundaries, 3, 1), Some((5, 6)));
        assert_eq!(utf16_range_to_bytes(&boundaries, 3, 2), None);
    }
}
