# Caldavar

A self-hosted server for **Heroes of Newerth 4.10.1**, written in Rust.

Caldavar brings back the online services the HoN client expects: the master server (login, store, stats, profiles), the chat server (channels, friends, clans, matchmaking), and the dedicated match servers that run the actual games. It ships as one executable. Drop `caldavar.exe` into a folder, run it, and it downloads and supervises everything else it needs.

It is meant for playing with friends on a LAN or a small VPS, for private and personal use only (see [License](#license)).

Caldavar is a Rust port built on the work of **Project KONGOR**, the open-source HoN revival. If you find it useful, please star the original C# projects too: [NEXUS](https://github.com/Project-KONGOR-Open-Source/NEXUS), [COMPEL](https://github.com/Project-KONGOR-Open-Source/COMPEL) and [PK-Server](https://github.com/ProjectKONGOR/PK-Server).

> Heroes of Newerth is the property of its respective owners. This project is not affiliated with or endorsed by them and does not distribute any game files.

---

## Contents

- [How it works](#how-it-works)
- [Features](#features)
- [Requirements](#requirements)
- [Quick start](#quick-start)
- [Setting up the client](#setting-up-the-client)
- [Playing over the internet](#playing-over-the-internet)
- [Configuration](#configuration)
- [Console commands](#console-commands)
- [Command line](#command-line)
- [Data files](#data-files)
- [Building from source](#building-from-source)
- [Credits](#credits)
- [License](#license)

---

## How it works

```
  HoN client (patched hon_x64.exe)
      │  HTTP :5555        login, store, stats, server list
      │  TCP  :11031       chat, friends, clans, matchmaking
      ▼
  ┌──────────────────────── caldavar.exe ────────────────────────┐
  │  master server (HTTP)   chat server (TCP)   match launcher   │
  └───────────────┬───────────────────────────────────┬──────────┘
                  │ TCP :11032 / :11033               │ starts, hides, restarts
                  ▼                                   ▼
        HoN match server manager + instances  (HoN Match Server\hon_x64.exe)
                  ▲
                  │ UDP :11235+  game traffic
       players' clients
```

- **Master server**: the PHP-style HTTP API the client calls (`client_requester.php`, `server_requester.php` and friends), including SRP login.
- **Chat server**: the binary TCP protocol for chat, presence, groups and matchmaking. Match servers and their manager connect to it too.
- **Match servers**: the games themselves are simulated by the official HoN dedicated server build. Caldavar downloads it from the Project KONGOR CDN, verifies every file with SHA-256, starts the manager with the right settings, keeps it running, and shuts it down when Caldavar exits.

## Features

**Accounts and login**
- SRP authentication compatible with the stock client; passwords are stored as hashes
- Sessions survive server restarts
- Every cosmetic is unlocked for every account: alt avatars, announcers, taunts, couriers, wards, icons, name colours, chat symbols

**Chat and social**
- Public and private channels with passwords, topics, kick, ban, silence, promote and an allow list
- Saved channels that are joined again at login
- Whispers, instant messages, away / do-not-disturb / invisible modes with auto-replies
- Friends with requests, online/in-game presence, friend groups, and an ignore list
- Clans: creation, invitations, ranks, clan channel, clan whispers
- Game invites, player and game info, spectating
- A WORDLE word game in any channel whose name starts with `WORDLE`

**Matches**
- Hosted (custom) games on real match servers
- Groups, queueing and PvP matchmaking (mode, map and region must match)
- Bot matches, with a local practice game as a fallback when no match server is free
- End-of-match statistics, match history, match summaries, hero statistics and ratings
- Match rewards and hero mastery levels with their rewards

**Store and extras**
- Every store page, daily specials, bundles and redeem codes
- Plinko and the ticket exchange
- In-game mail and front-page news, both written from the server console
- Hero guides (278 built-in guides) with votes, favourites and default guides
- Cloud backup of game settings

**Operations**
- One executable with a live, colour-coded log of every packet and request
- Automatic download, verification, start-up and supervision of the match servers
- Staff tools: kick, rename, give coins, maintenance notices, broadcast messages

Not supported: real-money purchases, quests (disabled, as on Project KONGOR), sub-accounts, and replay uploads.

## Requirements

- **Server:** Windows 10 or 11 (64-bit), about 3 GB of free disk space for the match server, and about 500 MB of RAM per match server instance.
- **Client:** a Heroes of Newerth **4.10.1** client (`hon_x64.exe`), such as the one distributed by Project KONGOR.

## Quick start

1. Put `caldavar.exe` in an empty folder (for example `C:\Caldavar\`). See [Building from source](#building-from-source) if you don't have it yet.
2. Double-click it. On the first run Caldavar:
   - creates `caldavar.toml` (settings) and `data\` (accounts, stats) next to the executable,
   - downloads the HoN match server (about 2.3 GB) into `HoN Match Server\` next to the executable, with a progress bar,
   - starts the master and chat servers, then the match server in the background.

   If the download is interrupted, run it again: finished files are verified and kept.
3. Create an account for every player by typing in the Caldavar window:
   ```
   add <name> <password>
   ```
4. Set up each player's client as described below, then log in.

Closing the Caldavar window stops the match servers too.

## Setting up the client

The client has the official server addresses built in, so it has to be pointed at your Caldavar server. There are two ways. Patching is recommended.

### Option A: patch `hon_x64.exe` (recommended)

**CaldavarPatch** is the companion tool, a separate MIT-licensed project in the `Patch` folder next to this one (see its own README for the full technical write-up). It rewrites the two server addresses that are stored inside `hon_x64.exe`:

| Built-in address | What the client uses it for |
|---|---|
| `masterserver.naeu.heroesofnewerth.com` | the default master server |
| `client.sea.heroesofnewerth.com` | the Ascension API host, which no launch argument can change |

Both values are std::string constants whose lengths are encoded in the machine code, so the tool rewrites the text and the length fields together. It finds each location with a byte signature and refuses to patch unless that signature occurs exactly once. [Option C](#option-c-patch-by-hand-ghidra-ida-or-a-hex-editor) explains every byte it changes, in case you want to patch by hand.

**Steps**

1. Close the game.
2. Build the tool, or use a prebuilt `CaldavarPatch.exe`:
   ```powershell
   cd ..\Patch
   cargo build --release
   ```
   The executable is `target\release\CaldavarPatch.exe`.
3. Patch the client with your server's address and HTTP port:
   ```powershell
   .\CaldavarPatch.exe "C:\Games\HoN\hon_x64.exe" 127.0.0.1:5555
   ```
   - Use `127.0.0.1:5555` when the server runs on the same PC, the server's LAN IP on a local network, or its public IP / host name over the internet.
   - The address must be plain ASCII without spaces and at most 30 characters.
   - The first run saves the original as `hon_x64.exe.orig` next to it.
   - You can patch again at any time, for example to change the IP. The tool always starts from the `.orig` backup.

   A successful run prints every offset it changed:
   ```
   backup   C:\Games\HoN\hon_x64.exe.orig
   patched  master server     string  file 0x015938  "127.0.0.1:5555"
   patched  master server     length  file 0x009F44  0x25 -> 0x0E
   patched  ascension server  string  file 0x0159E8  "127.0.0.1:5555"
   patched  ascension server  length  file 0x00A49B  0x1E -> 0x0E
   patched  ascension server  copy    file 0x00A504  LEA R8D,[R9-17] -> length 14
   done     C:\Games\HoN\hon_x64.exe now uses 127.0.0.1:5555
   ```
4. Start `hon_x64.exe` directly and log in with an account you created.

**Notes**

- Don't start a patched client through WILLOWMAKER or another updater: it synchronises `hon_x64.exe` back to the original.
- To undo the patch:
  ```powershell
  .\CaldavarPatch.exe "C:\Games\HoN\hon_x64.exe" --restore
  ```
- If your client came with a `KONGOR` folder (from WILLOWMAKER), you can keep its interface updates by starting the game with the same resource list WILLOWMAKER uses:
  ```powershell
  & "C:\Games\HoN\hon_x64.exe" -mod "base;game;KONGOR/configuration;KONGOR/updates;KONGOR/extensions;client"
  ```

### Option B: launch arguments (no patching)

Start an unmodified client with the server addresses on the command line:

```powershell
& "C:\Games\HoN\hon_x64.exe" -masterserver 127.0.0.1:5555 -webserver 127.0.0.1:5555 -messageserver 127.0.0.1:5555
```

This is how launchers such as WILLOWMAKER point the client at a server. The built-in Ascension host can't be changed this way, so features that use it still try the official address. That's why patching is recommended.

The Caldavar window prints the exact command for your server's address when it starts.

### Option C: patch by hand (Ghidra, IDA or a hex editor)

This section documents exactly what CaldavarPatch does, so you can reproduce it yourself or check it.

#### Reference binary

| | |
|---|---|
| File | `hon_x64.exe`, HoN 4.10.1 (Project KONGOR distribution) |
| Size | 199,168 bytes |
| SHA-256 | `64606f458f6aed0c3a8fa91de13167f259a35596ec54e996288d3862bffe53e8` |
| Image base | `0x140000000` |
| `.text` | VA `0x140001000`, file offset `0x400` → file offset = VA − `0x140000C00` |
| `.rdata` | VA `0x140015000`, file offset `0x13800` → file offset = VA − `0x140001800` |

If your file is different, don't use the addresses below. Search for the AOB signatures instead, and patch only if each one is found exactly once.

#### Where the addresses live

`hon_x64.exe` is a small launcher. Its main routine, `FUN_14000AA50` in Ghidra (called from `0x140009D55`), builds two `std::string` objects before it hands control to `k2_x64.dll`:

1. **Master server.** It allocates 48 bytes, sets size 37 and capacity 47, copies 37 bytes of text from `.rdata` plus a terminator, and passes the string to `CSystem::Init`. `k2_x64.dll` reads it back in `CHost::GetMasterServerAddress` (`0x1808C2F50`) and `CHost::GetMasterServerIP` (`0x1808C2F70`).
2. **Ascension host.** It allocates 32 bytes, sets size 30 and capacity 31, copies 30 bytes of text plus a terminator, then calls `FUN_140003CB0(K2System + 0x120, text, length)`, which copies it like `std::string::assign`. `k2_x64.dll` reads it in `CHost::GetAscensionServerAddress` (`0x1808C2EA0`).

Master server site:

```
14000AB27  BA 30 00 00 00                       MOV    EDX, 0x30                     ; heap_malloc(48)
14000AB2C  48 8B 0D ED AA 00 00                 MOV    RCX, [m_cMicroHeapManager]
14000AB33  48 8B 09                             MOV    RCX, [RCX]
14000AB36  FF 15 84 AB 00 00                    CALL   [MICRO_ALLOCATOR::heap_malloc]
14000AB3C  48 C7 84 24 B0 00 00 00 25 00 00 00  MOV    qword ptr [RSP+0xB0], 0x25    ; size = 37      <- patch 2
14000AB48  48 C7 84 24 B8 00 00 00 2F 00 00 00  MOV    qword ptr [RSP+0xB8], 0x2F    ; capacity = 47  (leave)
14000AB54  0F 10 05 DD C5 00 00                 MOVUPS XMM0, [0x140017138]           ; text 0..15     <- patch 1 is the text
14000AB5B  0F 11 00                             MOVUPS [RAX], XMM0
14000AB5E  0F 10 0D E3 C5 00 00                 MOVUPS XMM1, [0x140017148]           ; text 16..31
14000AB65  0F 11 48 10                          MOVUPS [RAX+0x10], XMM1
14000AB69  8B 0D E9 C5 00 00                    MOV    ECX, [0x140017158]            ; text 32..35
14000AB6F  89 48 20                             MOV    [RAX+0x20], ECX
14000AB72  0F B6 0D E3 C5 00 00                 MOVZX  ECX, byte ptr [0x14001715C]   ; text 36
14000AB79  88 48 24                             MOV    [RAX+0x24], CL
14000AB7C  C6 40 25 00                          MOV    byte ptr [RAX+0x25], 0x0      ; terminator
```

Ascension site:

```
14000B07B  BA 20 00 00 00                       MOV    EDX, 0x20                     ; heap_malloc(32)
14000B08A  FF 15 30 A6 00 00                    CALL   [MICRO_ALLOCATOR::heap_malloc]
14000B090  48 8B C8                             MOV    RCX, RAX
14000B093  48 C7 84 24 E8 00 00 00 1E 00 00 00  MOV    qword ptr [RSP+0xE8], 0x1E    ; size = 30      <- patch 4
14000B09F  41 B9 1F 00 00 00                    MOV    R9D, 0x1F                     ; capacity = 31  (leave)
14000B0A5  4C 89 8C 24 F0 00 00 00              MOV    [RSP+0xF0], R9
14000B0AD  0F 10 05 34 C1 00 00                 MOVUPS XMM0, [0x1400171E8]           ; text 0..15     <- patch 3 is the text
14000B0B4  0F 11 00                             MOVUPS [RAX], XMM0
14000B0B7  F2 0F 10 0D 39 C1 00 00              MOVSD  XMM1, [0x1400171F8]           ; text 16..23
14000B0BF  F2 0F 11 48 10                       MOVSD  [RAX+0x10], XMM1
14000B0C4  8B 05 36 C1 00 00                    MOV    EAX, [0x140017200]            ; text 24..27
14000B0CA  89 41 18                             MOV    [RCX+0x18], EAX
14000B0CD  0F B7 05 30 C1 00 00                 MOVZX  EAX, word ptr [0x140017204]   ; text 28..29
14000B0D4  66 89 41 1C                          MOV    [RCX+0x1C], AX
14000B0D8  C6 41 1E 00                          MOV    byte ptr [RCX+0x1E], 0x0      ; terminator
   ...
14000B0EE  48 05 20 01 00 00                    ADD    RAX, 0x120                    ; &K2System->ascension
   ...
14000B101  45 8D 41 FF                          LEA    R8D, [R9-0x1]                 ; length = 31-1 <- patch 5
14000B105  48 8B D1                             MOV    RDX, RCX
14000B108  48 8B C8                             MOV    RCX, RAX
14000B10B  E8 A0 8B FF FF                       CALL   FUN_140003CB0                 ; assign(dst, text, length)
```

#### The five patches

`L` is the length of your address (`host:port`), from 1 to 30 characters. The example uses `127.0.0.1:5555`, so `L` = 14 = `0x0E`.

| # | What | AOB (the byte to change is in brackets) | VA | File offset | Original | New value | Example |
|---|---|---|---|---|---|---|---|
| 1 | master text | `6D 61 73 74 65 72 73 65 72 76 65 72 2E 6E 61 65 75 2E 68 65 72 6F 65 73 6F 66 6E 65 77 65 72 74 68 2E 63 6F 6D 00` (`masterserver.naeu.heroesofnewerth.com`) | `0x140017138` | `0x15938` | 37 characters + `00` (38 bytes) | your address, then `00` up to the 38th byte | `31 32 37 2E 30 2E 30 2E 31 3A 35 35 35 35` + 24 × `00` |
| 2 | master size | `48 C7 84 24 B0 00 00 00 [25] 00 00 00 48 C7 84 24 B8 00 00 00 2F 00 00 00` | `0x14000AB44` | `0x9F44` | `25` | `L` | `0E` |
| 3 | Ascension text | `63 6C 69 65 6E 74 2E 73 65 61 2E 68 65 72 6F 65 73 6F 66 6E 65 77 65 72 74 68 2E 63 6F 6D 00` (`client.sea.heroesofnewerth.com`) | `0x1400171E8` | `0x159E8` | 30 characters + `00` (31 bytes) | your address, then `00` up to the 31st byte | `31 32 37 2E 30 2E 30 2E 31 3A 35 35 35 35` + 17 × `00` |
| 4 | Ascension size | `48 C7 84 24 E8 00 00 00 [1E] 00 00 00 41 B9 1F 00 00 00` | `0x14000B09B` | `0xA49B` | `1E` | `L` | `0E` |
| 5 | Ascension copy length | `45 8D 41 [FF] 48 8B D1 48 8B C8 E8` | `0x14000B104` | `0xA504` | `FF` (−1) | `L − 31` as a signed byte, which is `(0xE1 + L) & 0xFF` | `EF` (−17), giving `LEA R8D, [R9-0x11]` |

Why each one is needed:

- **Text (1, 3):** the code always copies the full original length (37 and 30 bytes), so the bytes after your address must be `00`.
- **Size (2, 4):** this is the `std::string` size field. If you leave it, the string keeps the old length, with `NUL` characters after your address.
- **Copy length (5):** the Ascension string is copied into `K2System + 0x120` with an explicit length taken from `R9 - 1`, so that length has to match `L` too. The master string is passed as a whole object, so it doesn't need this.
- **Capacity: leave it (`0x2F`, `0x1F`).** The engine treats a string with capacity ≤ 15 as an inline buffer (the function frees the text only when capacity is above `0xF`). Lowering it would make the engine read the heap pointer as text.

#### With Ghidra

1. Make a copy of `hon_x64.exe`, then **File → Import File** it and let auto-analysis run with the defaults.
2. Find each site with **Search → Memory** (`S`). Choose *Hex*, paste the AOB without the brackets, and press *Search All*: there must be exactly one result. You can also press `G` and type the VA.
3. Open **Window → Bytes** and enable editing (the pencil icon). For the two texts, select the string in the Listing and press `C` (*Clear Code Bytes*) first, then type the new bytes in the Bytes window.
4. Type the new bytes from the table. You can use **Patch Instruction** (`Ctrl+Shift+G`) on patches 2, 4 and 5 instead (for example change `0x25` to `0xe`, or `-0x1` to `-0x11`), as long as the instruction keeps its length.
5. Check that the Listing now shows `MOV qword ptr [RSP + 0xb0],0xe`, `MOV qword ptr [RSP + 0xe8],0xe` and `LEA R8D,[R9 + -0x11]`.
6. **File → Export Program**, format **Original File**, and save it as `hon_x64.exe`.

#### With IDA

1. Open a copy of `hon_x64.exe` (PE64) and wait for auto-analysis to finish. The image base is already `0x140000000`.
2. Find each site with **Search → Sequence of bytes** (`Alt+B`). Paste the AOB without brackets and tick *Find all occurrences*: there must be exactly one result. You can also press `G` and type the VA.
3. **Edit → Patch program → Change byte…** at the VA and type the new bytes. The dialog edits 16 bytes at a time, so do the 38-byte master text in three steps.
4. Check the disassembly: `mov qword ptr [rsp+…], 0Eh` twice and `lea r8d, [r9-11h]`.
5. **Edit → Patch program → Apply patches to input file…**

#### With a hex editor (HxD or any other)

1. Close the game and back up `hon_x64.exe`.
2. For each row of the table, go to the file offset (`Ctrl+G` in HxD) and check that the original bytes are there. Then overwrite them with the new bytes. Overwrite only: don't insert, or the file size changes.
3. Save. The file must still be exactly 199,168 bytes.

#### Check the result

- Search for the AOBs again: patches 2, 4 and 5 now show `0E` / `0E` / `EF` (for a 14-character address), and both texts read `127.0.0.1:5555` followed by zeros.
- Start the client. The Caldavar window logs `POST /client_requester.php f=pre_auth` when you log in.
- Compared with the original, only these ranges differ: `0x9F44`, `0xA49B`, `0xA504`, and the two texts from `0x15938` and `0x159E8`. That's exactly what `CaldavarPatch.exe` produces.

## Playing over the internet

1. Run Caldavar on a machine players can reach, such as a Windows VPS.
2. Open the ports (PowerShell as Administrator), and also in your VPS provider's firewall:
   ```powershell
   New-NetFirewallRule -DisplayName "Caldavar master" -Direction Inbound -Protocol TCP -LocalPort 5555 -Action Allow
   ```
   ```powershell
   New-NetFirewallRule -DisplayName "Caldavar chat" -Direction Inbound -Protocol TCP -LocalPort 11031 -Action Allow
   ```
   ```powershell
   New-NetFirewallRule -DisplayName "Caldavar games" -Direction Inbound -Protocol UDP -LocalPort 11235-11245,11435-11445 -Action Allow
   ```
   Ports 11032 and 11033 are only used by the match servers on the same machine, so keep them closed to the internet.
3. Patch the clients with the server's public IP or host name, for example `CaldavarPatch.exe "...\hon_x64.exe" 203.0.113.10:5555`.

With `public_address = "auto"` (the default), Caldavar answers every client with the address that client used to reach it, so local and remote players can share one server.

## Configuration

`caldavar.toml` is created next to the executable on the first run. Restart Caldavar after editing it.

| Key | Default | Meaning |
|---|---|---|
| `server_name` | `"CALDAVAR"` | server name, also the main chat channel |
| `bind_address` | `"0.0.0.0"` | interface to listen on |
| `public_address` | `"auto"` | address sent to clients, `auto` = the address each client connected to |
| `http_port` | `5555` | master server (HTTP) |
| `chat_client_port` | `11031` | chat server for players |
| `chat_match_server_port` | `11032` | chat server for match servers |
| `chat_manager_port` | `11033` | chat server for the match server manager |
| `players_per_team` | `5` | team size for PvP matchmaking |
| `game_version` | `"4.10.1.0"` | game version expected from clients and match servers |
| `verify_chat_auth_hash` | `true` | check the chat login hash |
| `accounts_file` | `"data/accounts.json"` | account database; the other data files go in the same folder |
| `extra_chat_channels` | `[]` | additional channels every player joins |
| `match_server_dir` | `"HoN Match Server"` | where the match server is installed, relative to the executable. The full path **must contain a space**, otherwise the HoN binary starts as a game client |
| `match_server_instances` | `1` | how many games can run at the same time |
| `match_server_location` | `"SEA"` | region shown in the server list and used by matchmaking |
| `match_server_name` | `"CALDAVAR"` | match server name |
| `match_server_cdn` | `"https://cdn.kongor.net/"` | where the match server files are downloaded from |
| `match_server_autostart` | `true` | download (if needed) and start the match server with Caldavar |
| `match_server_show_windows` | `false` | show the match server console windows |

## Console commands

Type these into the Caldavar window. `help` lists them too.

| Command | Description |
|---|---|
| `add <name> <password> [player\|host\|staff]` | create an account |
| `passwd <name> <password>` | change a password |
| `accounts`, `online`, `servers` | list accounts, connected players, match servers |
| `kick <name>` | disconnect a player |
| `rename <name> <new name>` | rename an account |
| `say <message>` | message every player |
| `give <name> <gold> <silver> [tickets]` | add or remove coins and Plinko tickets |
| `code <CODE> <gold> <silver> [tickets]`, `codes` | create a one-use redeem code, list codes |
| `mail <name\|all> <subject> \| <body>` | send in-game mail |
| `announce <title> \| <body>`, `announcements`, `unannounce <number>` | manage front-page news |
| `maintenance [chat\|matchmaking]` | show a maintenance notice to every player |
| `wordle <word>` | set the word for the WORDLE channels |
| `msync` | download or update the match server files |
| `mstart`, `mstop`, `mstatus` | start, stop or check the match server |
| `mshow`, `mhide` | show or hide the match server windows |
| `trace`, `hex`, `ping`, `http`, `body` (`on`/`off`) | packet trace, hex dumps, ping packets, HTTP trace, HTTP bodies |
| `cls`, `quit` | clear the window, stop the server |

## Command line

```
caldavar [serve]                                   run the server (default)
caldavar add-account <name> <password> [type]      type: player (default), host, staff
caldavar set-password <name> <password>
caldavar list-accounts
caldavar sync-match-server                         download or verify the match server files
```

## Data files

Everything Caldavar writes lives next to the executable:

| Path | Contents |
|---|---|
| `caldavar.toml` | settings |
| `data/accounts.json` | accounts, friends, clans, mail, redeem codes, news |
| `data/sessions.json` | active logins |
| `data/match_stats.json` | match results and statistics |
| `data/cloud/` | cloud backups of game settings |
| `data/wordle.json` | WORDLE progress |
| `data/match_server_host.json` | the generated match server host login |
| `logs/` | daily server logs |
| `HoN Match Server/` | the downloaded match server |

Back up `data/` to keep your accounts and statistics.

## Building from source

Install the Rust toolchain from <https://rustup.rs>, then:

```powershell
cargo build --release
```

The result is `target\release\caldavar.exe`. All game data Caldavar needs (store catalogue, guides, word lists) is compiled into the executable.

## Credits

Caldavar is an independent Rust implementation, built on the protocol research and data published by **Project KONGOR**:

- [NEXUS](https://github.com/Project-KONGOR-Open-Source/NEXUS): master and chat server behaviour, store and reward rules, and the hero guide collection
- [COMPEL](https://github.com/Project-KONGOR-Open-Source/COMPEL): how the match server is synchronised and launched
- [PK-Server](https://github.com/ProjectKONGOR/PK-Server): additional chat features and the WORDLE word lists

Thanks also to the Project KONGOR CDN, which hosts the match server distribution.

## License

Caldavar is free software, licensed under the **GNU Affero General Public License v3.0**. See [LICENSE](LICENSE).

The projects it builds on are licensed under the AGPL-3.0 (NEXUS, COMPEL) and the GPL-3.0 (PK-Server), so Caldavar keeps a compatible copyleft license.

The Project KONGOR **Terms And Conditions** apply in addition to the license, and take precedence where they conflict with it:

- no part of this code base may be used for financial gain of any kind, direct or indirect
- use beyond private or personal purposes is forbidden without the original author's explicit written consent, which may be revoked at any time
- any entity using this code base beyond private or personal purposes must grant the original author unrestricted access to the databases, servers and other infrastructure it uses

The companion CaldavarPatch tool contains no Project KONGOR code and is licensed separately under the MIT License.
