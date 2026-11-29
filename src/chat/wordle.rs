use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use super::opcodes::{self, status};
use super::packet::{PacketReader, PacketWriter};
use super::world::{World, admin_level};
use crate::state::AppState;

pub const BOT_ID: i32 = 556_853;
const BOT_NAME: &str = "^gW^yO^rR^cD^oL^mE";
const MAX_ATTEMPTS: i32 = 6;
const GAVE_UP: &str = "!giveup";

static DICTIONARY: LazyLock<Vec<&'static str>> = LazyLock::new(|| include_str!("wordle_words.txt").lines().collect());
static HON_WORDS: LazyLock<Vec<&'static str>> = LazyLock::new(|| include_str!("wordle_hon_words.txt").lines().collect());
static PUZZLE: Mutex<Option<(PathBuf, Puzzle)>> = Mutex::new(None);

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Puzzle {
    word: String,
    author: String,
    set_at: i64,
    guesses: BTreeMap<i32, Vec<String>>,
    remaining: BTreeMap<i32, i32>,
    winners: Vec<String>,
}

impl Puzzle {
    fn fresh(word: String, author: &str) -> Self {
        Self { word, author: author.to_string(), set_at: chrono::Utc::now().timestamp(), ..Self::default() }
    }

    fn remaining(&self, account_id: i32) -> i32 {
        self.remaining.get(&account_id).copied().unwrap_or(MAX_ATTEMPTS)
    }

    fn guesses(&self, account_id: i32) -> &[String] {
        self.guesses.get(&account_id).map(Vec::as_slice).unwrap_or_default()
    }

    fn score(&self, guess: &str) -> String {
        let word: Vec<char> = self.word.chars().collect();
        let guess: Vec<char> = guess.chars().collect();
        let mut unmatched: BTreeMap<char, i32> = BTreeMap::new();
        for (index, letter) in word.iter().enumerate() {
            if guess.get(index) != Some(letter) {
                *unmatched.entry(*letter).or_default() += 1;
            }
        }
        let (mut placed, mut misplaced) = (0, 0);
        let mut result = String::new();
        for (index, letter) in guess.iter().enumerate() {
            let upper = letter.to_ascii_uppercase();
            if word.get(index) == Some(letter) {
                placed += 1;
                result.push_str(&format!("^g{upper}"));
            } else if let Some(count) = unmatched.get_mut(letter).filter(|count| **count > 0) {
                *count -= 1;
                misplaced += 1;
                result.push_str(&format!("^y{upper}"));
            } else {
                result.push_str(&format!("^w{upper}"));
            }
        }
        format!("{result}^* correctly placed letters: {placed}, incorrectly placed letters: {misplaced}")
    }

    fn hint(&self, account_id: i32) -> String {
        let word: Vec<char> = self.word.chars().collect();
        let mut known = vec![false; word.len()];
        for guess in self.guesses(account_id).iter().filter(|guess| *guess != GAVE_UP) {
            for (index, letter) in guess.chars().enumerate() {
                if word.get(index) == Some(&letter) {
                    known[index] = true;
                }
            }
        }
        if let Some(next) = known.iter().position(|known| !known) {
            known[next] = true;
        }
        let shown: String = word
            .iter()
            .zip(&known)
            .map(|(letter, known)| if *known { format!("^g{}", letter.to_ascii_uppercase()) } else { "^w?".to_string() })
            .collect();
        format!("Hint: {shown}")
    }
}

fn in_dictionary(word: &str) -> bool {
    DICTIONARY.binary_search(&word).is_ok() || HON_WORDS.binary_search(&word).is_ok()
}

fn random_hon_word() -> String {
    let candidates: Vec<&str> = HON_WORDS.iter().copied().filter(|word| (4..=8).contains(&word.len())).collect();
    if candidates.is_empty() {
        return "newerth".to_string();
    }
    candidates[(rand::random::<u64>() % candidates.len() as u64) as usize].to_string()
}

fn store_path(state: &AppState) -> PathBuf {
    Path::new(&state.config.accounts_file).with_file_name("wordle.json")
}

fn load(path: &Path) -> Puzzle {
    let loaded: Option<Puzzle> = std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok());
    match loaded.filter(|puzzle| !puzzle.word.is_empty()) {
        Some(puzzle) => puzzle,
        None => Puzzle::fresh(random_hon_word(), "CALDAVAR"),
    }
}

fn save(path: &Path, puzzle: &Puzzle) {
    let written = serde_json::to_string_pretty(puzzle).map_err(anyhow::Error::from).and_then(|text| {
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, path)?;
        Ok(())
    });
    if let Err(error) = written {
        warn!("could not save {}: {error:#}", path.display());
    }
}

fn puzzle(state: &AppState) -> MutexGuard<'static, Option<(PathBuf, Puzzle)>> {
    let mut guard = PUZZLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.is_none() {
        let path = store_path(state);
        let puzzle = load(&path);
        *guard = Some((path, puzzle));
    }
    guard
}

pub fn is_channel(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    name == "wordle" || name.starts_with("wordle ")
}

// HandleChangedChannel `0x1806CA950`
pub fn write_bot(packet: PacketWriter) -> PacketWriter {
    packet
        .str(BOT_NAME)
        .i32(BOT_ID)
        .u8(status::CONNECTED)
        .u8(admin_level::LEADER)
        .str("")
        .str("white")
        .str("Default Icon")
        .i32(0)
}

// HandleChannelMessage `0x1806C9C70`
fn say(world: &World, account_id: i32, channel_id: i32, text: &str) {
    for line in text.lines() {
        world.send_to(account_id, PacketWriter::new(opcodes::CHANNEL_MSG).i32(BOT_ID).i32(channel_id).str(line).finish());
    }
}

fn rules(puzzle: &Puzzle, account_id: i32) -> String {
    let mut text = format!(
        "^*In WORDLE you have {MAX_ATTEMPTS} chances to guess a word related to Heroes of Newerth. After each guess you see how close it was:\n\
         ^gGreen^*: the letter is correct and in the right spot. ^yYellow^*: the letter is in the word but in another spot. ^wWhite^*: the letter is not in the word.\n\
         Each match you play gives you another try (up to {MAX_ATTEMPTS}). Commands: !hint, !giveup, !stats, !rules, !history\n\
         Today's word has ^w{}^* letters. You have ^w{}^* attempts left.",
        puzzle.word.len(),
        puzzle.remaining(account_id)
    );
    let previous: Vec<String> = puzzle.guesses(account_id).iter().filter(|guess| *guess != GAVE_UP).map(|guess| puzzle.score(guess)).collect();
    if !previous.is_empty() {
        text.push_str("\nYour attempts so far:\n");
        text.push_str(&previous.join("\n"));
    }
    text
}

pub fn welcome(state: &AppState, world: &World, account_id: i32, channel_name: &str) {
    let key = channel_name.trim().to_lowercase();
    let Some(channel) = world.channels.get(&key).filter(|channel| channel.members.contains(&account_id)) else { return };
    let text = puzzle(state).as_ref().map(|(_, puzzle)| rules(puzzle, account_id)).unwrap_or_default();
    say(world, account_id, channel.id, &text);
}

pub fn set_word(state: &AppState, word: &str, author: &str) -> Result<String, String> {
    let word = word.trim().to_ascii_lowercase();
    if !word.chars().all(|letter| letter.is_ascii_lowercase()) || !in_dictionary(&word) {
        return Err(format!("The word {word} is not in the dictionary."));
    }
    let mut guard = puzzle(state);
    let Some((path, puzzle)) = guard.as_mut() else { return Err("Wordle is unavailable.".into()) };
    let previous = std::mem::replace(puzzle, Puzzle::fresh(word.clone(), author));
    save(path, puzzle);
    info!("{author} set the wordle word to {word} (previous word {} was guessed by {} player(s))", previous.word, previous.winners.len());
    Ok(format!("New word has been assigned. The previous word {} was guessed by: {}", previous.word.to_uppercase(), previous.winners.join(", ")))
}

pub fn grant_attempt(state: &AppState, account_id: i32) {
    let mut guard = puzzle(state);
    let Some((path, puzzle)) = guard.as_mut() else { return };
    let remaining = puzzle.remaining(account_id);
    if remaining >= MAX_ATTEMPTS {
        return;
    }
    if remaining + 1 >= MAX_ATTEMPTS {
        puzzle.remaining.remove(&account_id);
    } else {
        puzzle.remaining.insert(account_id, remaining + 1);
    }
    save(path, puzzle);
}

pub fn handle_message(state: &AppState, world: &mut World, account_id: i32, body: &[u8]) -> anyhow::Result<bool> {
    let mut reader = PacketReader::new(body);
    let message = reader.str()?;
    let channel_id = reader.i32()?;
    let Some(channel) = world.channels.values().find(|channel| channel.id == channel_id && is_channel(&channel.name)) else {
        return Ok(false);
    };
    if !channel.members.contains(&account_id) {
        return Ok(true);
    }
    let Some(client) = world.clients.get_mut(&account_id) else { return Ok(true) };
    if !client.allow_message() {
        return Ok(true);
    }
    let (name, staff) = (client.display_name.clone(), client.staff);
    let message = message.trim();
    let reply = if staff && message.starts_with("!adminsetword ") {
        set_word(state, &message["!adminsetword ".len()..], &name).unwrap_or_else(|refusal| refusal)
    } else {
        guess(state, account_id, &name, staff, message)
    };
    say(world, account_id, channel_id, &reply);
    Ok(true)
}

fn guess(state: &AppState, account_id: i32, name: &str, staff: bool, message: &str) -> String {
    let mut guard = puzzle(state);
    let Some((path, puzzle)) = guard.as_mut() else { return "Wordle is unavailable.".into() };
    match message {
        "!rules" | "!help" => return rules(puzzle, account_id),
        "!hint" => return puzzle.hint(account_id),
        "!history" => {
            let previous: Vec<String> =
                puzzle.guesses(account_id).iter().filter(|guess| *guess != GAVE_UP).map(|guess| puzzle.score(guess)).collect();
            return if previous.is_empty() { "You have not guessed yet.".into() } else { previous.join("\n") };
        }
        "!stats" => {
            let names = if puzzle.winners.len() < 20 { format!(": {}", puzzle.winners.join(", ")) } else { String::new() };
            return format!("The word has been guessed by {} player(s){names}.", puzzle.winners.len());
        }
        "!adminstats" if staff => {
            return format!("The word ^g{}^* was set by ^w{}^*.", puzzle.word.to_uppercase(), puzzle.author);
        }
        _ => {}
    }
    let word = puzzle.word.clone();
    let guesses = puzzle.guesses(account_id).to_vec();
    if message == GAVE_UP {
        if !guesses.iter().any(|guess| guess == GAVE_UP) {
            puzzle.guesses.entry(account_id).or_default().push(GAVE_UP.to_string());
            save(path, puzzle);
        }
        return format!("Better luck next time! Today's word was ^g{}^*.", word.to_uppercase());
    }
    let attempt = message.to_ascii_lowercase();
    if attempt.chars().count() != word.chars().count() {
        return format!("The secret word is {} letters long, try another word.", word.chars().count());
    }
    if !attempt.chars().all(|letter| letter.is_ascii_lowercase()) || !in_dictionary(&attempt) {
        return format!("The word {attempt} is not in the dictionary.");
    }
    if guesses.iter().any(|guess| guess == GAVE_UP) {
        return format!("{}\nYou already gave up. Today's word was ^g{}^*.", puzzle.score(&attempt), word.to_uppercase());
    }
    if guesses.contains(&word) {
        return format!("{}\nYou already won. Today's word was ^g{}^*.", puzzle.score(&attempt), word.to_uppercase());
    }
    if guesses.contains(&attempt) {
        return puzzle.score(&attempt);
    }
    let remaining = puzzle.remaining(account_id);
    if remaining <= 0 {
        return "No attempts left. Play a match to gain another attempt!".into();
    }
    let scored = puzzle.score(&attempt);
    puzzle.guesses.entry(account_id).or_default().push(attempt.clone());
    let text = if attempt == word {
        if !puzzle.winners.iter().any(|winner| winner == name) {
            puzzle.winners.push(name.to_string());
        }
        info!("{name} solved the wordle {word}");
        format!("{scored}\nCongratulations, you won!")
    } else {
        puzzle.remaining.insert(account_id, remaining - 1);
        match remaining - 1 {
            0 => format!("{scored}\nNo attempts left. Play a match to gain another attempt!"),
            left => format!("{scored}\n^w{left}^* attempts left."),
        }
    };
    save(path, puzzle);
    text
}
