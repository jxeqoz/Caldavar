use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use super::opcodes::{self, status};
use super::packet::{PacketReader, PacketWriter};
use super::world::{MAX_CHANNELS_PER_CLIENT, World};
use crate::state::AppState;

pub const BOT_ID: i32 = 556_853;
pub const BOT_ADMIN_LEVEL: u8 = 3;
pub const TOPIC: &str = "Welcome to ^gW^yO^rR^cD^oL^mE^*! Guess a word related to the game Heroes of Newerth and have fun doing so!";
const BOT_NAME: &str = "^gW^yO^rR^cD^oL^mE";
const PREFIX: &str = "WORDLE ";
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
    fn fresh(word: &str, author: &str) -> Self {
        Self { word: word.to_string(), author: author.to_string(), set_at: chrono::Utc::now().timestamp(), ..Self::default() }
    }

    fn remaining(&self, account_id: i32) -> i32 {
        self.remaining.get(&account_id).copied().unwrap_or(MAX_ATTEMPTS)
    }

    fn guesses(&self, account_id: i32) -> &[String] {
        self.guesses.get(&account_id).map(Vec::as_slice).unwrap_or_default()
    }

    fn add_guess(&mut self, account_id: i32, guess: &str) {
        let guesses = self.guesses.entry(account_id).or_default();
        if !guesses.iter().any(|existing| existing == guess) {
            guesses.push(guess.to_string());
        }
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

    fn rules(&self, account_id: i32) -> String {
        let attempts: Vec<String> = self.guesses(account_id).iter().filter(|guess| !guess.starts_with('!')).map(|guess| self.score(guess)).collect();
        let extra = if attempts.is_empty() { String::new() } else { format!("You've made the following attempts:\r\n{}", attempts.join("\r\n")) };
        format!(
            "^*In WORDLE, you have 6 chances to guess a word. After each guess, the game tells you how close your guess was:\r\n\r\n\
             ^gGreen^*: The letter is correct and in the right spot.\r\n\
             ^yYellow^*: The letter is in the word but in the wrong spot.\r\n\
             ^wWhite^*: The letter is not in the word.\r\n\r\n\
             The goal is to guess the word before you run out of tries! Each game played gives you another try (up to a maximum of 6). \
             Available commands: !hint, !giveup, !stats, !rules, !history\r\n\r\n\
             Today's word length is ^w{}^* characters. You have ^w{}^* attempts left. {extra}",
            self.word.chars().count(),
            self.remaining(account_id)
        )
    }

    fn hint(&self, account_id: i32) -> String {
        let word: Vec<char> = self.word.chars().collect();
        let mut shown: Vec<String> = vec!["^w?".to_string(); word.len()];
        let mut guessed = vec![false; word.len()];
        for guess in self.guesses(account_id).iter().filter(|guess| !guess.starts_with('!')) {
            for (index, letter) in guess.chars().enumerate() {
                if word.get(index) == Some(&letter) {
                    guessed[index] = true;
                    shown[index] = format!("^g{}", letter.to_ascii_uppercase());
                }
            }
        }
        if let Some(next) = guessed.iter().position(|guessed| !guessed) {
            shown[next] = format!("^g{}", word[next].to_ascii_uppercase());
        }
        format!("Hint: ^g{}", shown.concat())
    }
}

fn in_dictionary(word: &str) -> bool {
    DICTIONARY.binary_search(&word).is_ok() || HON_WORDS.binary_search(&word).is_ok()
}

fn ago(timestamp: i64) -> String {
    let seconds = (chrono::Utc::now().timestamp() - timestamp).max(0);
    let (count, unit) = match seconds {
        0..60 => return "now".to_string(),
        60..3_600 => (seconds / 60, "minute"),
        3_600..86_400 => (seconds / 3_600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

fn load(path: &Path) -> Puzzle {
    let loaded: Option<Puzzle> = std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok());
    loaded.filter(|puzzle| !puzzle.word.is_empty()).unwrap_or_else(|| Puzzle::fresh("clarity", "[PLNT]dps_build"))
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
        let path = Path::new(&state.config.accounts_file).with_file_name("wordle.json");
        let loaded = load(&path);
        *guard = Some((path, loaded));
    }
    guard
}

pub fn is_channel(name: &str) -> bool {
    name.starts_with(PREFIX)
}

// HandleChangedChannel `0x1806CA950`
pub fn write_bot(packet: PacketWriter) -> PacketWriter {
    packet
        .str(BOT_NAME)
        .i32(BOT_ID)
        .u8(status::CONNECTED)
        .u8(BOT_ADMIN_LEVEL)
        .str("legacy")
        .str("white")
        .str("Default Icon")
        .i32(0)
}

// HandleChannelMessage `0x1806C9C70`
fn say(world: &World, account_id: i32, channel_id: i32, text: &str) {
    world.send_to(account_id, PacketWriter::new(opcodes::CHANNEL_MSG).i32(BOT_ID).i32(channel_id).str(text).finish());
}

// HandleChatOptions `0x180694E90`
fn trigger(world: &World, account_id: i32, command: &str) {
    world.send_to(
        account_id,
        PacketWriter::new(opcodes::OPTIONS).bool(false).bool(true).bool(false).bool(false).bool(false).bool(true).str(command).finish(),
    );
}

fn channel_of(world: &World, key: &str, account_id: i32) -> Option<i32> {
    world.channels.get(key).filter(|channel| channel.members.contains(&account_id)).map(|channel| channel.id)
}

pub fn welcome(state: &AppState, world: &World, account_id: i32, requested_name: &str) {
    if !is_channel(requested_name) {
        return;
    }
    let Some(channel_id) = channel_of(world, &requested_name.trim().to_lowercase(), account_id) else { return };
    let text = puzzle(state).as_ref().map(|(_, puzzle)| puzzle.rules(account_id)).unwrap_or_default();
    say(world, account_id, channel_id, &text);
}

pub fn join(state: &AppState, world: &mut World, account_id: i32) {
    let Some(client) = world.clients.get(&account_id) else { return };
    let already = client.channels.iter().any(|key| world.channels.get(key).is_some_and(|channel| is_channel(&channel.name)));
    if already || (!client.staff && client.channels.len() >= MAX_CHANNELS_PER_CLIENT) {
        return;
    }
    for number in 1..=10_000 {
        let name = format!("{PREFIX}{number}");
        world.join_channel(account_id, &name);
        if channel_of(world, &name.to_lowercase(), account_id).is_some() {
            welcome(state, world, account_id, &name);
            return;
        }
    }
}

pub fn set_word(state: &AppState, word: &str, author: &str) -> String {
    let word = word.trim().to_lowercase();
    if !in_dictionary(&word) {
        return format!("The word {word} is not in the dictionary.");
    }
    let mut guard = puzzle(state);
    let Some((path, puzzle)) = guard.as_mut() else { return String::new() };
    let previous = std::mem::replace(puzzle, Puzzle::fresh(&word, author));
    save(path, puzzle);
    info!("{author} set the wordle word to {word}");
    format!("New word has been assigned successfully. Previous word was guessed by: {}", previous.winners.join(","))
}

pub fn grant_attempt(state: &AppState, account_id: i32) {
    let mut guard = puzzle(state);
    let Some((path, puzzle)) = guard.as_mut() else { return };
    let remaining = puzzle.remaining(account_id);
    if remaining == MAX_ATTEMPTS - 1 {
        puzzle.remaining.remove(&account_id);
    } else if remaining < MAX_ATTEMPTS - 1 {
        puzzle.remaining.insert(account_id, remaining + 1);
    } else {
        return;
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
    let Some(client) = world.clients.get(&account_id) else { return Ok(true) };
    let (name, staff) = (client.display_name.clone(), client.staff);
    if let Some(word) = message.strip_prefix("!adminsetword ").filter(|_| staff) {
        let reply = set_word(state, word, &name);
        say(world, account_id, channel_id, &reply);
        return Ok(true);
    }
    let mut guard = puzzle(state);
    let Some((path, puzzle)) = guard.as_mut() else { return Ok(true) };
    let reply = |text: &str| say(world, account_id, channel_id, text);
    match message.as_str() {
        "!adminstats" if staff => {
            reply(&format!("The word ^g{}^* was set by ^w{}^* {}.", puzzle.word.to_uppercase(), puzzle.author, ago(puzzle.set_at)));
            return Ok(true);
        }
        "!rules" | "!help" => {
            reply(&puzzle.rules(account_id));
            return Ok(true);
        }
        "!hint" => {
            reply(&puzzle.hint(account_id));
            return Ok(true);
        }
        "!stats" => {
            let extra = if puzzle.winners.len() < 20 { format!(": {}", puzzle.winners.join(",")) } else { String::new() };
            reply(&format!("The word has been guessed by {} player(s){extra}.", puzzle.winners.len()));
            return Ok(true);
        }
        "!history" => {
            for guess in puzzle.guesses(account_id).iter().filter(|guess| !guess.starts_with('!')) {
                reply(&puzzle.score(guess));
            }
            return Ok(true);
        }
        _ => {}
    }
    let guess = message.to_lowercase().trim().to_string();
    let word = puzzle.word.clone();
    let shout = word.to_uppercase();
    if message == GAVE_UP {
        puzzle.add_guess(account_id, GAVE_UP);
        save(path, puzzle);
        trigger(world, account_id, "Trigger WordleResult defeat");
        reply(&format!("Better luck next time! Today's word was: ^g{shout}."));
        return Ok(true);
    }
    if guess.chars().count() != word.chars().count() {
        reply(&format!("The secret word is {} characters long, try another word.", word.chars().count()));
        return Ok(true);
    }
    if !in_dictionary(&guess) {
        reply(&format!("The word {guess} is not in the dictionary."));
        return Ok(true);
    }
    let guesses = puzzle.guesses(account_id).to_vec();
    if guesses.iter().any(|existing| existing == GAVE_UP) {
        reply(&puzzle.score(&guess));
        reply(&format!("By the way, you already gave up! Todays word was ^g{shout}."));
        return Ok(true);
    }
    if guesses.contains(&word) {
        reply(&puzzle.score(&guess));
        reply(&format!("By the way, you already won! Todays word was ^g{shout})."));
        return Ok(true);
    }
    if guesses.contains(&guess) {
        reply(&puzzle.score(&guess));
        return Ok(true);
    }
    let mut remaining = puzzle.remaining(account_id);
    if remaining <= 0 {
        reply("No attempts left. Play a match to gain another attempt!");
        return Ok(true);
    }
    let (command, extra) = if guess == word {
        reply("Congratulations, you won!");
        puzzle.winners.push(name.clone());
        info!("{name} solved the wordle {word}");
        ("Trigger WordleResult victory".to_string(), String::new())
    } else {
        remaining -= 1;
        let extra = if remaining == 0 {
            "\r\nNo attempts left. Play a match to gain another attempt!".to_string()
        } else {
            format!("\r\n^w{remaining}^* attempts left.")
        };
        (format!("Trigger WordleAttemptsLeft {remaining}"), extra)
    };
    puzzle.remaining.insert(account_id, remaining);
    puzzle.add_guess(account_id, &guess);
    reply(&format!("{}{extra}", puzzle.score(&guess)));
    trigger(world, account_id, &command);
    save(path, puzzle);
    Ok(true)
}
