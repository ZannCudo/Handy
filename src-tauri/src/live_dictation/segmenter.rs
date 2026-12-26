//! Where one caption ends and the next begins. Pure logic, no audio or
//! engine, so the rules can be tested on their own.

/// Audio is 16 kHz mono throughout.
pub const SAMPLE_RATE: usize = 16_000;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Silence that ends a segment. The voice detector's own hangover (450 ms)
    /// comes before any silence counted here.
    pub pause: usize,
    /// Past this length, a shorter silence is enough.
    pub soft_max: usize,
    pub short_pause: usize,
    /// A segment is cut here even mid-speech, so latency and memory stay
    /// bounded on continuous speech.
    pub hard_max: usize,
}

const fn ms(ms: usize) -> usize {
    ms * SAMPLE_RATE / 1000
}

impl Limits {
    /// A streaming model shows words as they arrive, so segments can be long.
    pub const STREAMING: Limits = Limits {
        pause: ms(350),
        soft_max: ms(20_000),
        short_pause: ms(100),
        hard_max: ms(40_000),
    };

    /// Phrase by phrase, text only appears when a segment ends.
    pub const PHRASE: Limits = Limits {
        pause: ms(250),
        soft_max: ms(8_000),
        short_pause: ms(60),
        hard_max: ms(16_000),
    };
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// The audio opens a new segment (and belongs to it).
    Start,
    /// The audio belongs to the open segment.
    Continue,
}

#[derive(Debug)]
pub struct Segmenter {
    limits: Limits,
    open: bool,
    length: usize,
    silence: usize,
}

impl Segmenter {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            open: false,
            length: 0,
            silence: 0,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Speech the voice detector let through.
    pub fn speech(&mut self, samples: usize) -> Step {
        let step = if self.open {
            Step::Continue
        } else {
            self.open = true;
            self.length = 0;
            Step::Start
        };
        self.silence = 0;
        self.length += samples;
        step
    }

    /// Silence: dropped by the voice detector, or no audio at all.
    pub fn silence(&mut self, samples: usize) {
        if self.open {
            self.silence += samples;
            self.length += samples;
        }
    }

    /// Whether the open segment should end now. Closes it if so.
    pub fn take_end(&mut self) -> bool {
        let limits = self.limits;
        let end = self.open
            && (self.silence >= limits.pause
                || (self.length >= limits.soft_max && self.silence >= limits.short_pause)
                || self.length >= limits.hard_max);
        if end {
            self.open = false;
        }
        end
    }

    /// Closes any open segment, e.g. on stop. Returns whether one was open.
    pub fn close(&mut self) -> bool {
        std::mem::replace(&mut self.open, false)
    }
}

/// The complete sentences at the start of `text` that are followed by more
/// text, as a byte length. Zero if there are none. Used to move finished
/// sentences out of a long-running stream without waiting for a pause.
pub fn complete_sentences(text: &str) -> usize {
    /// Shorter "sentences" are usually abbreviations or numbering.
    const MIN_CHARS: usize = 12;

    let mut end = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        let cut = index + c.len_utf8();
        // CJK full stops need no space after them.
        let wide = matches!(c, '。' | '？' | '！');
        let narrow = matches!(c, '.' | '?' | '!' | '؟' | '।')
            && chars.peek().is_some_and(|(_, next)| next.is_whitespace());
        if (wide || narrow) && !text[cut..].trim().is_empty() {
            let sentence = text[end..cut].trim();
            // "Dr.", "vs.", and initialisms such as "U.S."
            let abbreviation = c == '.'
                && sentence
                    .rsplit(char::is_whitespace)
                    .next()
                    .map(|word| word.trim_end_matches('.'))
                    .is_some_and(|word| word.chars().count() <= 2 || word.contains('.'));
            if (wide || sentence.chars().count() >= MIN_CHARS) && !abbreviation {
                end = cut;
            }
        }
    }
    end
}

/// How much of `current`, in bytes, an earlier pass over less of the same
/// audio also heard: the part unlikely to change again. Ends between words.
pub fn agreement(previous: &str, current: &str) -> usize {
    let mut end = 0;
    let mut earlier = previous.chars();
    let mut chars = current.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        if earlier.next() != Some(c) {
            break;
        }
        // Chinese and Japanese have no spaces; any character ends a word.
        let boundary = c >= '\u{3000}'
            || chars
                .peek()
                .is_none_or(|(_, next)| !next.is_alphanumeric() && *next != '\'');
        if boundary {
            end = index + c.len_utf8();
        }
    }
    end
}

/// What of a stream's final text hasn't been emitted yet, given the prefix
/// already emitted from its committed text.
pub fn remainder<'a>(full: &'a str, emitted: &str) -> &'a str {
    if let Some(rest) = full.strip_prefix(emitted) {
        return rest;
    }
    // The final text can differ slightly in spacing from the committed
    // prefix; skip as many characters, ignoring whitespace.
    let mut skip = emitted.chars().filter(|c| !c.is_whitespace()).count();
    for (index, c) in full.char_indices() {
        if skip == 0 {
            return &full[index..];
        }
        if !c.is_whitespace() {
            skip -= 1;
        }
    }
    ""
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        pause: 100,
        soft_max: 1_000,
        short_pause: 30,
        hard_max: 2_000,
    };

    #[test]
    fn silence_before_speech_is_ignored() {
        let mut segmenter = Segmenter::new(LIMITS);
        segmenter.silence(10_000);
        assert!(!segmenter.take_end());
        assert_eq!(segmenter.speech(10), Step::Start);
        assert_eq!(segmenter.speech(10), Step::Continue);
    }

    #[test]
    fn a_pause_ends_the_segment_once() {
        let mut segmenter = Segmenter::new(LIMITS);
        segmenter.speech(50);
        segmenter.silence(99);
        assert!(!segmenter.take_end());
        segmenter.silence(1);
        assert!(segmenter.take_end());
        assert!(!segmenter.take_end());
        assert_eq!(segmenter.speech(10), Step::Start);
    }

    #[test]
    fn speech_resets_the_pause() {
        let mut segmenter = Segmenter::new(LIMITS);
        segmenter.speech(50);
        segmenter.silence(90);
        segmenter.speech(50);
        segmenter.silence(90);
        assert!(!segmenter.take_end());
    }

    #[test]
    fn a_long_segment_ends_at_a_short_pause_or_the_hard_limit() {
        let mut segmenter = Segmenter::new(LIMITS);
        segmenter.speech(1_000);
        segmenter.silence(30);
        assert!(segmenter.take_end());

        segmenter.speech(1_999);
        assert!(!segmenter.take_end());
        segmenter.speech(1);
        assert!(segmenter.take_end());
    }

    #[test]
    fn close_reports_whether_a_segment_was_open() {
        let mut segmenter = Segmenter::new(LIMITS);
        assert!(!segmenter.close());
        segmenter.speech(1);
        assert!(segmenter.close());
        assert!(!segmenter.is_open());
    }

    #[test]
    fn sentences_are_cut_only_when_more_text_follows() {
        let text = "This is the first one. And the sec";
        assert_eq!(&text[..complete_sentences(text)], "This is the first one.");
        assert_eq!(complete_sentences("This is the first one."), 0);
        assert_eq!(complete_sentences("This is the first one. "), 0);
    }

    #[test]
    fn abbreviations_and_decimals_do_not_end_a_sentence() {
        assert_eq!(complete_sentences("We met with Dr. Smith today"), 0);
        assert_eq!(complete_sentences("The value is about 3.5 percent"), 0);
        assert_eq!(complete_sentences("It happens in the U.S. a lot"), 0);
    }

    #[test]
    fn cjk_sentences_need_no_space() {
        let text = "今天天气很好。我们";
        assert_eq!(&text[..complete_sentences(text)], "今天天气很好。");
    }

    #[test]
    fn several_sentences_are_taken_together() {
        let text = "The first sentence is here. Is this the second one? Third";
        assert_eq!(
            &text[..complete_sentences(text)],
            "The first sentence is here. Is this the second one?"
        );
    }

    #[test]
    fn agreement_keeps_whole_words_both_passes_heard() {
        let current = "the weather is nicer today";
        let length = agreement("the weather is nice", current);
        assert_eq!(&current[..length], "the weather is");
        assert_eq!(agreement("", "anything"), 0);
        assert_eq!(agreement("same text", "same text"), 9);
        let current = "今天天气很好";
        assert_eq!(&current[..agreement("今天天", current)], "今天天");
    }

    #[test]
    fn remainder_skips_what_was_emitted() {
        assert_eq!(remainder("One two. Three", "One two."), " Three");
        // Spacing differs between committed and final text.
        assert_eq!(remainder("One  two. Three", "One two.").trim(), "Three");
        assert_eq!(remainder("One", "One two."), "");
        assert_eq!(remainder("héllo wörld. ñ", "héllo wörld.").trim(), "ñ");
    }
}
