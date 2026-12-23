//! What is said to be written differently: "comma" as a comma, "new line"
//! as a line break, and "undo that" as a command. And how a piece of
//! dictated text joins the text before the caret.

/// How a sign stands between its neighbours.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// After a word, a space behind it: , . ) ”
    Close,
    /// Before a word: ( “
    Open,
    /// Between two words without spaces: -
    Join,
    /// Between two words with spaces: –
    Apart,
    /// A line break.
    Break,
}

use Kind::{Apart, Break, Close, Join, Open};

/// What is said, what is written, and whether the words are also said when
/// they are meant ("a period of time").
type Sign = (&'static str, &'static str, Kind, bool);

const EN: &[Sign] = &[
    ("comma", ",", Close, false),
    ("period", ".", Close, true),
    ("full stop", ".", Close, false),
    ("question mark", "?", Close, false),
    ("exclamation mark", "!", Close, false),
    ("exclamation point", "!", Close, false),
    ("semicolon", ";", Close, false),
    ("colon", ":", Close, true),
    ("ellipsis", "…", Close, false),
    ("dot dot dot", "…", Close, false),
    ("hyphen", "-", Join, false),
    ("dash", "–", Apart, true),
    ("open parenthesis", "(", Open, false),
    ("close parenthesis", ")", Close, false),
    ("open bracket", "[", Open, false),
    ("close bracket", "]", Close, false),
    ("open quote", "“", Open, false),
    ("close quote", "”", Close, false),
    ("end quote", "”", Close, false),
    ("new line", "\n", Break, false),
    ("newline", "\n", Break, false),
    ("new paragraph", "\n\n", Break, false),
];
const DE: &[Sign] = &[
    ("komma", ",", Close, false),
    ("punkt", ".", Close, true),
    ("fragezeichen", "?", Close, false),
    ("ausrufezeichen", "!", Close, false),
    ("semikolon", ";", Close, false),
    ("strichpunkt", ";", Close, false),
    ("doppelpunkt", ":", Close, false),
    ("auslassungspunkte", "…", Close, false),
    ("bindestrich", "-", Join, false),
    ("gedankenstrich", "–", Apart, false),
    ("klammer auf", "(", Open, false),
    ("klammer zu", ")", Close, false),
    ("anführungszeichen auf", "„", Open, false),
    ("anführungszeichen zu", "“", Close, false),
    ("neue zeile", "\n", Break, false),
    ("neuer absatz", "\n\n", Break, false),
];
const FR: &[Sign] = &[
    ("virgule", ",", Close, false),
    ("point virgule", " ;", Close, false),
    ("point-virgule", " ;", Close, false),
    ("point d'interrogation", " ?", Close, false),
    ("point d'exclamation", " !", Close, false),
    ("points de suspension", "…", Close, false),
    ("deux points", " :", Close, true),
    ("deux-points", " :", Close, false),
    ("point", ".", Close, true),
    ("trait d'union", "-", Join, false),
    ("ouvrir la parenthèse", "(", Open, false),
    ("fermer la parenthèse", ")", Close, false),
    ("ouvrez les guillemets", "« ", Open, false),
    ("fermez les guillemets", " »", Close, false),
    ("à la ligne", "\n", Break, false),
    ("nouvelle ligne", "\n", Break, false),
    ("nouveau paragraphe", "\n\n", Break, false),
];
const ES: &[Sign] = &[
    ("coma", ",", Close, true),
    ("punto y coma", ";", Close, false),
    ("punto y aparte", ".\n", Break, false),
    ("punto y seguido", ".", Close, false),
    ("dos puntos", ":", Close, true),
    ("puntos suspensivos", "…", Close, false),
    ("punto", ".", Close, true),
    ("abrir interrogación", "¿", Open, false),
    ("cerrar interrogación", "?", Close, false),
    ("signo de interrogación", "?", Close, false),
    ("abrir exclamación", "¡", Open, false),
    ("cerrar exclamación", "!", Close, false),
    ("signo de exclamación", "!", Close, false),
    ("guion", "-", Join, true),
    ("abrir paréntesis", "(", Open, false),
    ("cerrar paréntesis", ")", Close, false),
    ("abrir comillas", "«", Open, false),
    ("cerrar comillas", "»", Close, false),
    ("nueva línea", "\n", Break, false),
    ("nuevo párrafo", "\n\n", Break, false),
];
const IT: &[Sign] = &[
    ("virgola", ",", Close, false),
    ("punto e virgola", ";", Close, false),
    ("punto interrogativo", "?", Close, false),
    ("punto di domanda", "?", Close, false),
    ("punto esclamativo", "!", Close, false),
    ("due punti", ":", Close, true),
    ("puntini di sospensione", "…", Close, false),
    ("punto", ".", Close, true),
    ("trattino", "-", Join, false),
    ("aperta parentesi", "(", Open, false),
    ("chiusa parentesi", ")", Close, false),
    ("aperte virgolette", "«", Open, false),
    ("chiuse virgolette", "»", Close, false),
    ("a capo", "\n", Break, false),
    ("nuova riga", "\n", Break, false),
    ("nuovo paragrafo", "\n\n", Break, false),
];
const PT: &[Sign] = &[
    ("vírgula", ",", Close, false),
    ("ponto e vírgula", ";", Close, false),
    ("ponto de interrogação", "?", Close, false),
    ("ponto de exclamação", "!", Close, false),
    ("dois pontos", ":", Close, true),
    ("reticências", "…", Close, false),
    ("ponto final", ".", Close, false),
    ("ponto", ".", Close, true),
    ("hífen", "-", Join, false),
    ("abrir parênteses", "(", Open, false),
    ("fechar parênteses", ")", Close, false),
    ("abrir aspas", "“", Open, false),
    ("fechar aspas", "”", Close, false),
    ("nova linha", "\n", Break, false),
    ("novo parágrafo", "\n\n", Break, false),
];
const NL: &[Sign] = &[
    ("komma", ",", Close, false),
    ("punt", ".", Close, true),
    ("vraagteken", "?", Close, false),
    ("uitroepteken", "!", Close, false),
    ("puntkomma", ";", Close, false),
    ("dubbele punt", ":", Close, false),
    ("koppelteken", "-", Join, false),
    ("haakje openen", "(", Open, false),
    ("haakje sluiten", ")", Close, false),
    ("nieuwe regel", "\n", Break, false),
    ("nieuwe alinea", "\n\n", Break, false),
];
const SV: &[Sign] = &[
    ("komma", ",", Close, true),
    ("kommatecken", ",", Close, false),
    ("punkt", ".", Close, true),
    ("frågetecken", "?", Close, false),
    ("utropstecken", "!", Close, false),
    ("semikolon", ";", Close, false),
    ("kolon", ":", Close, false),
    ("bindestreck", "-", Join, false),
    ("ny rad", "\n", Break, false),
    ("nytt stycke", "\n\n", Break, false),
];
const PL: &[Sign] = &[
    ("przecinek", ",", Close, false),
    ("kropka", ".", Close, true),
    ("znak zapytania", "?", Close, false),
    ("pytajnik", "?", Close, false),
    ("wykrzyknik", "!", Close, false),
    ("średnik", ";", Close, false),
    ("dwukropek", ":", Close, false),
    ("wielokropek", "…", Close, false),
    ("łącznik", "-", Join, true),
    ("myślnik", "–", Apart, false),
    ("otwórz nawias", "(", Open, false),
    ("zamknij nawias", ")", Close, false),
    ("nowa linia", "\n", Break, false),
    ("nowy wiersz", "\n", Break, false),
    ("nowy akapit", "\n\n", Break, false),
];
const CS: &[Sign] = &[
    ("čárka", ",", Close, true),
    ("tečka", ".", Close, true),
    ("otazník", "?", Close, false),
    ("vykřičník", "!", Close, false),
    ("středník", ";", Close, false),
    ("dvojtečka", ":", Close, false),
    ("tři tečky", "…", Close, false),
    ("spojovník", "-", Join, false),
    ("pomlčka", "–", Apart, false),
    ("otevřít závorku", "(", Open, false),
    ("zavřít závorku", ")", Close, false),
    ("nový řádek", "\n", Break, false),
    ("nový odstavec", "\n\n", Break, false),
];
const SK: &[Sign] = &[
    ("čiarka", ",", Close, true),
    ("bodka", ".", Close, true),
    ("otáznik", "?", Close, false),
    ("výkričník", "!", Close, false),
    ("bodkočiarka", ";", Close, false),
    ("dvojbodka", ":", Close, false),
    ("tri bodky", "…", Close, false),
    ("spojovník", "-", Join, false),
    ("pomlčka", "–", Apart, false),
    ("otvoriť zátvorku", "(", Open, false),
    ("zatvoriť zátvorku", ")", Close, false),
    ("nový riadok", "\n", Break, false),
    ("nový odsek", "\n\n", Break, false),
];
const HU: &[Sign] = &[
    ("vessző", ",", Close, false),
    ("pont", ".", Close, true),
    ("kérdőjel", "?", Close, false),
    ("felkiáltójel", "!", Close, false),
    ("pontosvessző", ";", Close, false),
    ("kettőspont", ":", Close, false),
    ("kötőjel", "-", Join, false),
    ("gondolatjel", "–", Apart, false),
    ("új sor", "\n", Break, false),
    ("új bekezdés", "\n\n", Break, false),
];
const RO: &[Sign] = &[
    ("virgulă", ",", Close, false),
    ("punct și virgulă", ";", Close, false),
    ("semnul întrebării", "?", Close, false),
    ("semnul exclamării", "!", Close, false),
    ("două puncte", ":", Close, true),
    ("punct", ".", Close, true),
    ("cratimă", "-", Join, false),
    ("linie nouă", "\n", Break, false),
    ("rând nou", "\n", Break, false),
    ("paragraf nou", "\n\n", Break, false),
];
const RU: &[Sign] = &[
    ("запятая", ",", Close, false),
    ("точка с запятой", ";", Close, false),
    ("точка", ".", Close, true),
    ("вопросительный знак", "?", Close, false),
    ("восклицательный знак", "!", Close, false),
    ("двоеточие", ":", Close, false),
    ("многоточие", "…", Close, false),
    ("дефис", "-", Join, false),
    ("тире", "—", Apart, false),
    ("открыть скобку", "(", Open, false),
    ("закрыть скобку", ")", Close, false),
    ("новая строка", "\n", Break, false),
    ("новый абзац", "\n\n", Break, false),
];
const UK: &[Sign] = &[
    ("кома", ",", Close, true),
    ("крапка з комою", ";", Close, false),
    ("крапка", ".", Close, true),
    ("знак питання", "?", Close, false),
    ("знак оклику", "!", Close, false),
    ("двокрапка", ":", Close, false),
    ("три крапки", "…", Close, false),
    ("дефіс", "-", Join, false),
    ("тире", "—", Apart, false),
    ("новий рядок", "\n", Break, false),
    ("новий абзац", "\n\n", Break, false),
];
const TR: &[Sign] = &[
    ("virgül", ",", Close, false),
    ("noktalı virgül", ";", Close, false),
    ("nokta", ".", Close, true),
    ("soru işareti", "?", Close, false),
    ("ünlem işareti", "!", Close, false),
    ("iki nokta", ":", Close, true),
    ("üç nokta", "…", Close, false),
    ("kısa çizgi", "-", Join, false),
    ("yeni satır", "\n", Break, false),
    ("yeni paragraf", "\n\n", Break, false),
];
const KO: &[Sign] = &[
    ("쉼표", ",", Close, false),
    ("마침표", ".", Close, false),
    ("물음표", "?", Close, false),
    ("느낌표", "!", Close, false),
    ("줄 바꿈", "\n", Break, false),
    ("줄바꿈", "\n", Break, false),
    ("새 단락", "\n\n", Break, false),
];
// written without spaces: found anywhere in the text
const JA: &[Sign] = &[
    ("読点", "、", Close, false),
    ("句点", "。", Close, false),
    ("疑問符", "？", Close, false),
    ("はてなマーク", "？", Close, false),
    ("感嘆符", "！", Close, false),
    ("びっくりマーク", "！", Close, false),
    ("かぎかっこ閉じ", "」", Close, false),
    ("かぎかっこ", "「", Open, false),
    ("改行", "\n", Break, false),
    ("新しい段落", "\n\n", Break, false),
];
const ZH: &[Sign] = &[
    ("逗号", "，", Close, false),
    ("逗號", "，", Close, false),
    ("句号", "。", Close, false),
    ("句號", "。", Close, false),
    ("问号", "？", Close, false),
    ("問號", "？", Close, false),
    ("感叹号", "！", Close, false),
    ("感嘆號", "！", Close, false),
    ("冒号", "：", Close, false),
    ("冒號", "：", Close, false),
    ("分号", "；", Close, false),
    ("分號", "；", Close, false),
    ("顿号", "、", Close, false),
    ("頓號", "、", Close, false),
    ("换行", "\n", Break, false),
    ("換行", "\n", Break, false),
    ("新段落", "\n\n", Break, false),
];

fn signs(language: &str) -> &'static [Sign] {
    match language {
        "en" => EN,
        "de" => DE,
        "fr" => FR,
        "es" => ES,
        "it" => IT,
        "pt" => PT,
        "nl" => NL,
        "sv" => SV,
        "pl" => PL,
        "cs" => CS,
        "sk" => SK,
        "hu" => HU,
        "ro" => RO,
        "ru" => RU,
        "uk" => UK,
        "tr" => TR,
        "ko" => KO,
        "ja" => JA,
        "zh" | "yue" => ZH,
        _ => &[],
    }
}

/// The languages whose signs can be spoken.
pub const LANGUAGES: &[&str] = &[
    "en", "de", "fr", "es", "it", "pt", "nl", "sv", "pl", "cs", "sk", "hu", "ro", "ru", "uk", "tr",
    "ko", "ja", "zh", "yue",
];

/// What can be said in `language`, and what it writes, for the settings
/// window.
pub fn phrases(language: &str) -> impl Iterator<Item = (&'static str, &'static str)> {
    signs(language).iter().map(|s| (s.0, s.1))
}

/// What takes back the last utterance and what ends dictation in
/// `language`.
pub fn commands(language: &str) -> (&'static [&'static str], &'static [&'static str]) {
    COMMANDS
        .iter()
        .find(|c| c.0 == language)
        .map_or((&[], &[]), |c| (c.1, c.2))
}

/// Something said to the editor instead of written.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    /// Take back what was dictated last.
    Undo,
    /// Stop listening.
    Stop,
}

/// What says so in each language: undo, stop. Only as an utterance of its
/// own.
const COMMANDS: &[(&str, &[&str], &[&str])] = &[
    (
        "en",
        &["undo that", "delete that", "scratch that"],
        &["stop dictation", "stop listening"],
    ),
    (
        "de",
        &["rückgängig", "das löschen", "lösche das"],
        &["diktat beenden", "diktat stoppen"],
    ),
    (
        "fr",
        &["annuler", "efface ça", "supprime ça"],
        &["arrêter la dictée", "arrête la dictée"],
    ),
    (
        "es",
        &["deshacer", "borra eso"],
        &["detener dictado", "parar dictado"],
    ),
    (
        "it",
        &["annulla", "cancella"],
        &["ferma dettatura", "termina dettatura"],
    ),
    (
        "pt",
        &["desfazer", "apaga isso", "apagar isso"],
        &["parar ditado", "terminar ditado"],
    ),
    (
        "nl",
        &["ongedaan maken", "verwijder dat"],
        &["dicteren stoppen", "stop dicteren"],
    ),
    (
        "sv",
        &["ångra", "ta bort det"],
        &["stoppa diktering", "sluta lyssna"],
    ),
    (
        "pl",
        &["cofnij", "usuń to"],
        &["zakończ dyktowanie", "stop dyktowanie"],
    ),
    (
        "cs",
        &["zpět", "smaž to"],
        &["ukončit diktování", "konec diktování"],
    ),
    (
        "sk",
        &["späť", "vymaž to", "zmaž to"],
        &["ukončiť diktovanie", "koniec diktovania"],
    ),
    (
        "hu",
        &["visszavonás", "töröld ezt"],
        &["diktálás vége", "diktálás leállítása"],
    ),
    ("ro", &["anulează", "șterge asta"], &["oprește dictarea"]),
    (
        "ru",
        &["отменить", "удали это"],
        &["остановить диктовку", "закончить диктовку"],
    ),
    (
        "uk",
        &["скасувати", "видали це"],
        &["зупинити диктування", "закінчити диктування"],
    ),
    (
        "tr",
        &["geri al", "bunu sil"],
        &["dikteyi durdur", "dikteyi bitir"],
    ),
    (
        "ko",
        &["실행 취소", "지워 줘"],
        &["받아쓰기 중지", "받아쓰기 종료"],
    ),
    (
        "ja",
        &["取り消し", "元に戻す"],
        &["音声入力停止", "音声入力終了"],
    ),
    ("zh", &["撤销", "删除这个"], &["停止听写", "结束听写"]),
];

fn is_mark(c: char) -> bool {
    matches!(
        c,
        ',' | '.' | '!' | '?' | ';' | ':' | '…' | '。' | '、' | '，' | '？' | '！' | '：' | '；'
    )
}

fn ends_sentence(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…' | '。' | '？' | '！')
}

/// The word without the signs around it, in small letters. The apostrophes
/// are the plain ones.
fn plain(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
        .replace('’', "'")
}

pub fn command(text: &str, language: &str) -> Option<Command> {
    let said: Vec<String> = text.split_whitespace().map(plain).collect();
    let said = said.join(" ");
    let (undo, stop) = commands(language);
    if undo.contains(&said.as_str()) {
        Some(Command::Undo)
    } else if stop.contains(&said.as_str()) {
        Some(Command::Stop)
    } else {
        None
    }
}

/// Whether `text` is no speech but what Whisper writes for noise and
/// silence: sounds in brackets, and the credits of the subtitles it learnt
/// from.
pub fn is_noise(text: &str) -> bool {
    let t = text.trim();
    let wrapped = [('[', ']'), ('(', ')'), ('*', '*'), ('♪', '♪')]
        .iter()
        .any(|(a, b)| t.starts_with(*a) && t.ends_with(*b));
    let low = t.to_lowercase();
    let credits = [
        "amara.org",
        "thanks for watching",
        "thank you for watching",
        "titulky vytvořil",
        "sous-titrage st",
        "untertitel im auftrag",
        "untertitelung des zdf",
        "ご視聴ありがとうございました",
        "字幕由",
    ];
    !t.chars().any(char::is_alphanumeric)
        || wrapped
        || (t.chars().count() < 80 && credits.iter().any(|c| low.contains(c)))
}

/// Takes the signs the model wrote by itself out of `text`, for people who
/// say theirs. Those inside words and numbers stay (3.5, e.g).
pub fn without_marks(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut small = false;
    for (i, c) in chars.iter().enumerate() {
        let inside = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric());
        let within = i > 0
            && inside(chars.get(i - 1))
            && inside(chars.get(i + 1))
            // full-width signs have no spaces around them
            && c.is_ascii();
        if is_mark(*c) && !within {
            small |= ends_sentence(*c);
            if !c.is_ascii() && *c != '…' {
                out.push(' ');
            }
            continue;
        }
        if small && c.is_alphanumeric() {
            // the next sentence's capital, but not in "I" or "NASA"
            small = false;
            let next = chars.get(i + 1);
            if next.is_some_and(|n| n.is_lowercase()) {
                out.extend(c.to_lowercase());
                continue;
            }
        }
        out.push(*c);
    }
    out
}

/// Words before "period" and the like that mean the word.
const MEANT_AFTER: &[&str] = &[
    // English
    "a", "an", "the", "this", "that", "each", "every", "any", "long", "short", "same", "time",
    "trial", "grace", "first", "second", "last", "no", // German and Swedish
    "der", "den", "dem", "ein", "einen", "einem", "dieser", "diesen", "jeder", "en", "ett",
    // French, Spanish, Italian, Portuguese, Romanian
    "le", "un", "ce", "au", "du", "el", "este", "ese", "il", "questo", "o", "um", "este", "ao",
    // Dutch, Hungarian, Turkish
    "de", "het", "een", "az", "egy", "bir", "bu",
];

/// Writes the signs that are said in `text`.
pub fn punctuate(text: &str, language: &str) -> String {
    let signs = signs(language);
    if signs.is_empty() {
        return text.trim().to_string();
    }
    if matches!(language, "ja" | "zh" | "yue") {
        return punctuate_unspaced(text, signs);
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out = Writer::default();
    let mut i = 0;
    while i < words.len() {
        // "literal comma" writes the word
        if language == "en" && plain(words[i]) == "literal" && find(&words, i + 1, signs).is_some()
        {
            out.word(words[i + 1]);
            i += 2;
            continue;
        }
        let found = find(&words, i, signs).filter(|(sign, n)| {
            let after = words.get(i + n);
            let marked = |w: &str| w.ends_with(is_mark);
            let before = i.checked_sub(1).map(|b| words[b]);
            if !sign.3 {
                return true;
            }
            // a word that is also said for itself: only where a sign fits
            let meant =
                before.is_some_and(|w| !marked(w) && MEANT_AFTER.contains(&plain(w).as_str()));
            let fits = after.is_none()
                || marked(words[i + n - 1])
                || before.is_some_and(marked)
                || (language != "de"
                    && after.is_some_and(|w| w.starts_with(char::is_uppercase)))
                // another sign follows
                || after.is_some() && find(&words, i + n, signs).is_some_and(|(s, _)| !s.3);
            fits && !meant
        });
        match found {
            Some((sign, n)) => {
                out.sign(sign);
                i += n;
            }
            None => {
                out.word(words[i]);
                i += 1;
            }
        }
    }
    out.text
}

/// The sign said by the words from `at` on, and how many words it takes.
fn find(words: &[&str], at: usize, signs: &'static [Sign]) -> Option<(&'static Sign, usize)> {
    signs
        .iter()
        .filter_map(|s| {
            let n = s.0.split(' ').count();
            let said = words.get(at..at + n)?;
            s.0.split(' ')
                .zip(said)
                .all(|(a, b)| plain(b) == a)
                .then_some((s, n))
        })
        .max_by_key(|(_, n)| *n)
}

#[derive(Default)]
struct Writer {
    text: String,
    /// The next word follows without a space.
    tight: bool,
    /// The next word starts a sentence.
    capital: bool,
    /// The text ends in a sign that was said, not one the model wrote.
    said: bool,
}

impl Writer {
    fn word(&mut self, word: &str) {
        self.said = false;
        if !self.text.is_empty() && !self.tight {
            self.text.push(' ');
        }
        self.tight = false;
        if std::mem::take(&mut self.capital) {
            self.text.push_str(&capital(word));
        } else {
            self.text.push_str(word);
        }
    }

    fn sign(&mut self, sign: &Sign) {
        let (_, written, kind, _) = *sign;
        match kind {
            // the sign said takes the place of the one the model wrote
            Close if written.trim().starts_with(is_mark) => self.drop_marks(),
            Break if written.starts_with('.') => self.drop_marks(),
            Join | Apart | Open => {
                // a comma where the speaker paused to say it
                self.drop_comma();
            }
            _ => {}
        }
        if matches!(kind, Open | Apart) && !self.text.is_empty() && !self.tight {
            self.text.push(' ');
        }
        if kind == Break {
            self.drop_comma();
            self.text.truncate(self.text.trim_end_matches(' ').len());
        }
        self.text.push_str(written);
        self.said = true;
        self.tight = matches!(kind, Open | Join | Break);
        let sentence = kind == Break || (kind == Close && written.ends_with(ends_sentence));
        // an opening quote keeps the capital for the word in it
        self.capital = sentence || (kind == Open && self.capital);
    }

    fn drop_comma(&mut self) {
        if !self.said && self.text.ends_with(',') {
            self.text.pop();
        }
    }

    fn drop_marks(&mut self) {
        let end = self.text.trim_end_matches(is_mark).len();
        self.text.truncate(end);
    }
}

fn capital(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn punctuate_unspaced(text: &str, signs: &[Sign]) -> String {
    let mut out = String::new();
    let mut rest = text.trim();
    while let Some(c) = rest.chars().next() {
        let found = signs
            .iter()
            .filter(|s| rest.starts_with(s.0))
            .max_by_key(|s| s.0.len());
        match found {
            Some(s) => {
                if s.2 != Open {
                    let end = out.trim_end_matches(|c| is_mark(c) || c == ' ').len();
                    // a full stop before a line break is meant
                    if s.2 != Break {
                        out.truncate(end);
                    }
                }
                out.push_str(s.1);
                rest = &rest[s.0.len()..];
                // the marks around the word said
                rest = rest.trim_start_matches(|c| is_mark(c) || c == ' ');
            }
            None => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    out
}

fn is_unspaced(c: char) -> bool {
    matches!(c as u32,
        0x3000..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0xff00..=0xff60
        | 0x0e00..=0x0eff | 0x1000..=0x109f | 0x1780..=0x17ff | 0x20000..=0x3ffff)
}

/// How a dictated text goes in after the text `before` the caret (as much
/// of its line as is known): how many characters before the caret it takes
/// the place of, and what to write.
///
/// `follows`: `before` ends in what was dictated just now, so a sign said
/// after a pause can take the place of the full stop the model wrote.
pub fn join(before: &str, text: &str, follows: bool) -> (usize, String) {
    let Some(first) = text.chars().next() else {
        return (0, String::new());
    };
    let last = before.chars().last();
    if first == '\n' {
        return (0, text.to_string());
    }
    let mark = text.trim_start().starts_with(is_mark);
    if mark {
        let old = before.chars().rev().take_while(|c| is_mark(*c)).count();
        return (if follows { old } else { 0 }, text.to_string());
    }
    let tight = match last {
        None => true,
        Some(l) => {
            l.is_whitespace()
                || matches!(
                    l,
                    '(' | '[' | '{' | '“' | '„' | '«' | '「' | '¿' | '¡' | '/' | '-'
                )
                || matches!(first, ')' | ']' | '}' | '”' | '»' | '」')
                || (is_unspaced(l) && is_unspaced(first))
        }
    };
    let space = if tight { "" } else { " " };
    (0, format!("{space}{text}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_are_written() {
        let p = |t: &str| punctuate(t, "en");
        assert_eq!(
            p("Dear John comma new line thank you"),
            "Dear John,\nThank you"
        );
        // what the model puts around the words goes
        assert_eq!(p("Hello, comma, world. Exclamation mark."), "Hello, world!");
        assert_eq!(
            p("How are you question mark I am fine period"),
            "How are you? I am fine."
        );
        assert_eq!(
            p("He said open quote hello close quote and left full stop"),
            "He said “hello” and left."
        );
        assert_eq!(
            p("A well hyphen known fact, open parenthesis see below close parenthesis."),
            "A well-known fact (see below)"
        );
        assert_eq!(
            p("First paragraph. New paragraph. Second one."),
            "First paragraph.\n\nSecond one."
        );
        assert_eq!(p("Nothing to do here."), "Nothing to do here.");
        assert_eq!(p(""), "");
    }

    #[test]
    fn words_that_are_meant_stay() {
        let p = |t: &str| punctuate(t, "en");
        assert_eq!(p("It was a period of peace."), "It was a period of peace.");
        assert_eq!(p("After a long period."), "After a long period.");
        assert_eq!(p("The colon is an organ."), "The colon is an organ.");
        assert_eq!(p("That is all period"), "That is all.");
        assert_eq!(p("Write a literal comma here"), "Write a comma here");
        assert_eq!(punctuate("Das ist ein Punkt.", "de"), "Das ist ein Punkt.");
        assert_eq!(punctuate("Das war alles Punkt", "de"), "Das war alles.");
    }

    #[test]
    fn signs_of_other_languages() {
        assert_eq!(
            punctuate("Ahoj čiarka ako sa máš otáznik", "sk"),
            "Ahoj čiarka ako sa máš?"
        );
        assert_eq!(
            punctuate("Ahoj, čiarka, ako sa máš? Otáznik.", "sk"),
            "Ahoj, ako sa máš?"
        );
        assert_eq!(
            punctuate("Prvý riadok bodka nový riadok druhý", "sk"),
            "Prvý riadok.\nDruhý"
        );
        assert_eq!(
            punctuate("Hallo Komma Welt Ausrufezeichen", "de"),
            "Hallo, Welt!"
        );
        assert_eq!(punctuate("Ça va point d’interrogation", "fr"), "Ça va ?");
        assert_eq!(
            punctuate("Fin punto y aparte otra cosa", "es"),
            "Fin.\nOtra cosa"
        );
        assert_eq!(
            punctuate("こんにちは、読点、元気ですか疑問符改行はい", "ja"),
            "こんにちは、元気ですか？\nはい"
        );
        assert_eq!(punctuate("你好逗号世界句号", "zh"), "你好，世界。");
        // a language without them is left alone
        assert_eq!(
            punctuate(" Hei maailma pilkku ", "fi"),
            "Hei maailma pilkku"
        );
    }

    #[test]
    fn every_language_has_its_words() {
        for l in LANGUAGES {
            assert!(phrases(l).any(|(_, w)| w.starts_with('\n')), "{l}");
            for (said, _) in phrases(l) {
                assert_eq!(said, said.to_lowercase(), "{l}");
            }
        }
    }

    #[test]
    fn commands_stand_alone() {
        assert_eq!(command("Undo that.", "en"), Some(Command::Undo));
        assert_eq!(command(" Stop dictation!", "en"), Some(Command::Stop));
        assert_eq!(command("Do not undo that.", "en"), None);
        assert_eq!(command("Koniec diktovania.", "sk"), Some(Command::Stop));
        assert_eq!(command("Undo that.", "fi"), None);
    }

    #[test]
    fn noise_is_not_written() {
        for t in [
            "[BLANK_AUDIO]",
            " (music)",
            "♪ la la ♪",
            "...",
            "",
            "Thanks for watching!",
            "Titulky vytvořil JohnyX.",
        ] {
            assert!(is_noise(t), "{t}");
        }
        assert!(!is_noise("Thank you."));
        assert!(!is_noise("(a) and (b), then c"));
    }

    #[test]
    fn only_the_signs_said() {
        assert_eq!(
            without_marks("Hello, world. How are you?"),
            "Hello world how are you"
        );
        assert_eq!(
            without_marks("It is 3.5, not 4. I know. NASA."),
            "It is 3.5 not 4 I know NASA"
        );
    }

    #[test]
    fn joins_the_text_before() {
        assert_eq!(join("", "Hello.", false), (0, "Hello.".into()));
        assert_eq!(join("Hi.", "Hello.", false), (0, " Hello.".into()));
        assert_eq!(join("Hi. ", "Hello.", false), (0, "Hello.".into()));
        assert_eq!(join("(", "see", false), (0, "see".into()));
        // a comma said after a pause replaces the model's full stop
        assert_eq!(join("Hello.", ",", true), (1, ",".into()));
        assert_eq!(join("e.g.", ",", false), (0, ",".into()));
        assert_eq!(join("Hello.", "\nBye", true), (0, "\nBye".into()));
        assert_eq!(join("你好", "世界", false), (0, "世界".into()));
        assert_eq!(join("Hi", "", false), (0, String::new()));
    }
}
