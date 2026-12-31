<h1 align="center">⚖️ Libra</h1>

<p align="center">
<b>A self-hosted answer engine — a Perplexity you run yourself.</b><br>
Ask in plain language, get a cited answer from the open web, on your own hardware.<br>
Rust + axum + SQLite, an optional Redis cache, a Next.js front end.<br>
One binary serves the API and the pre-built UI.
</p>

<p align="center">
<img src="docs/screenshots/answer.png" alt="A Libra answer: markdown with inline [n] citations, a sources rail, and follow-up questions" width="1200">
</p>

<p align="center">
<a href="LICENSE">MIT</a> · <a href="#quickstart">Quickstart</a> · <a href="#how-it-works">How it works</a> · <a href="#memory">Memory</a> · <a href="#the-automator">The Automator</a> · <a href="#http-api">HTTP API</a> · <a href="#configuration">Configuration</a>
</p>

<p align="center">
<a href="https://buymeacoffee.com/chakyiu"><img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" alt="Buy Me A Coffee" height="40"></a>
</p>

---

## What you get

- **Cited answers, not links.** Every claim carries an `[n]` that points at the source it came from. Copy with citations, or export the turn as `.md`.
- **Mermaid diagrams.** A fenced `mermaid` block renders inline as a chart in light or dark; invalid source stays readable instead of blanking the answer.
- **Two lengths.** A short answer leads with the result and stops. A **discussion report** plans 4–6 sections from the same research and writes them one after another — still cited, still one stream.
- **A research loop you can tune.** `Fast` runs one round of searches, `Balance` adds a follow-up round, `Deep` adds two. The same question, three levels of effort.
- **Any model you already have.** Ollama, LM Studio, vLLM, OpenAI, OpenRouter, Anthropic, Gemini, or any OpenAI-compatible server — and a different model for the answer, the background chores, and the reranking.
- **Search that degrades gracefully.** SearxNG, Brave, Tavily, Exa, DuckDuckGo, Bing HTML scraping, Firecrawl and optional Agent-Reach, tried in an order you set per result kind. No key? Self-hosted SearxNG works alone.
- **Answers that do things.** Calculator, currency conversion, world clock, weather (Open-Meteo) and stock quotes with charts (Nasdaq) render as blocks above the prose.
- **Your files and your photos.** Upload `txt`, `md`, `csv`, `pdf`, `docx` or images; documents are chunked, embedded and retrieved by cosine similarity, images go to a vision model.
- **Video understanding.** Paste a YouTube (`youtube.com`, `youtu.be`) or Bilibili (`bilibili.com`, `b23.tv`) link into a question. The light model chooses how many frames to read (up to 120 for cost control), and Libra spaces them across the full video instead of stopping at the first 120 seconds. The configured vision-capable answer model reads those frames one at a time and uses the readings to answer the request — a summary is organized around the video's content and progression rather than a frame-by-frame description. The extraction timeout is the video duration plus 120 seconds. It prefers a video stream up to 640 px wide and falls back to other playable formats when necessary, including portrait videos. `yt-dlp` and `ffmpeg` must be on `PATH`.
- **Image and video results, a Discover feed** (tech, finance, art, sports, entertainment) that opens a thread summarising the story, and optional image generation.
- **An Automator.** Cron jobs Libra runs for you: one shell line inside a throwaway [microsandbox](https://github.com/superradcompany/microsandbox) microVM, or a saved question whose answer is filed as a thread. Per-job timezone, the last run's output sitting in the list itself, run-now, and a message when a run ends — a webhook per job, or Telegram for the whole instance. Or say one sentence and the AI helper writes the job.
- **Saved memory.** After a successful answer, Libra can store a short summary of a preference or standing fact — reply language, units, timezone, tools — and recall it on a later question. You can edit, pause, pin, delete, or clear those memories. Secrets are refused. Memory never plans searches.
- **Multilingual.** Ask in Chinese, get a Chinese answer and a Chinese thread title. A recalled reply-language preference wins unless this request names another language.
- **Stops, survives, reloads.** Answers stream over SSE; reloading mid-answer restores the partial turn and keeps polling. Stopping keeps what was written. No accounts, no cookies, no telemetry.
- **Optional access token.** Set one env var and every `/api` call needs it; cross-origin access is closed by default. See [Securing it](#securing-it).
- **Made for reading.** Serif or sans answer typeface, an answer-width slider, Light / Dark / System appearance, Paper or GitHub palette, `/` to ask from anywhere, `N` for a new thread. Paper Light is the default. Paper is the current look; GitHub Light and GitHub Dark use Primer colors. System follows the OS for whichever palette is selected. Settings has Theme and Palette; the topbar menu lists Light, Dark, System, Paper, and GitHub.

<p align="center">
<b>Dark mode</b> — the same thread at 2 a.m. &nbsp;·&nbsp; <b>The empty state</b> is the whole onboarding.<br>
<img src="docs/screenshots/answer-dark.png" alt="Dark theme" width="590"> <img src="docs/screenshots/home.png" alt="Home" width="590">
</p>

<p align="center">
<b>Settings → Model providers</b>: one Fetch models action fills both pickers. &nbsp;·&nbsp; <b>On a phone</b>: the same thread, sources in a sheet.<br>
<img src="docs/screenshots/settings.png" alt="Model providers settings" width="590"> <img src="docs/screenshots/mobile-sources.png" alt="Mobile sources sheet" width="250">
</p>

## How it works

```
question
  ↓
classify          normal / coding / follow-up / quick lookup, + should the answer carry images or videos
  ↓               → calculator · world clock · weather · stock quotes
plan searches     the light model picks the queries, in the question's language
  ↓
search rounds     fast = 1 round · balance = 2 · deep = 3
  ↓
filter → rerank   the light model drops dead sources, the rerank model orders the rest
  ↓
answer            the answer model writes, citing [n] for every claim
  ↓               → a discussion report outlines 4–6 sections first, then writes them one by one
  ↓               → saved memories are recalled here, never during search planning
sources (live candidates) · references · images · videos · follow-up questions · recalled memories
  ↓
extract           after a done answer, the light model may save or update short summaries
```

Uploaded documents (chunked + embedded) and attached images are retrieved alongside the web
searches and land in the same reference list. A turn that answers from attached text documents
pauses both memory recall and automatic saving. Recalled memories stream as a `memory` block.
Everything through the answer streams to the browser as blocks over one SSE connection, and every
block is stored, so a thread reloads exactly as it was answered. Extraction after a `done` answer
is server-side: it does not emit saved summaries over SSE. After Close, those rows are on the
Memory page and from `GET /api/memories`.

Nothing about that path belongs to the browser. An [Automator](#the-automator) prompt job calls the
same `ask()` on a timer and files the same thread, which is why a scheduled answer looks exactly
like one you asked for. Prompt jobs skip memory.

### Why this shape

| | [Vane](https://github.com/ItzCrazyKns/Vane) (what this is a rebuild of) | Libra |
|---|---|---|
| backend | Next.js (Node) | Rust (axum), single static binary |
| storage | SQLite (drizzle) | SQLite (sqlx, WAL) |
| cache | none | Redis: search results, Discover articles, currency rates |
| research loop | native tool-calling, 2–25 iterations | plan the queries, then 1, 2 or 3 search rounds (fast, balance, deep) |
| providers | OpenAI/Anthropic/Gemini/Groq/Ollama/… | OpenAI-compatible (incl. OpenRouter, Ollama, LM Studio), Anthropic, Gemini |
| search | SearxNG only | SearxNG, Brave, Tavily, Exa, DuckDuckGo, Bing HTML scrape, Firecrawl and optional Agent-Reach — per-kind ordered fallback |
| UI | full React app | lean Next.js app, statically exported and served by the Rust binary |

The research loop is the main behavioural deviation. Upstream drives a multi-iteration agent
through native tool calls, which needs a strong model. Libra instead asks the **fast** model what
to search first, runs those queries, then asks it what to search next. Balance does one follow-up
round, Deep does two, Fast stops after the first. The fast model then drops sources that cannot
help, the **rerank** model orders what remains, and Libra reads the question's links and
those sources before the **answer** model writes. When Agent-Reach found the source, that
CLI reads first. Other pages use a plain HTTP fetch when the HTML is already a document,
then [Obscura](https://github.com/h4ckf0r0day/obscura) when it is installed: it runs the
page's scripts and, in a stealth build, fetches with a browser-like TLS fingerprint.
Without the binary, Libra keeps the HTTP result.

Three model slots, so a 7B local model can plan and filter while a bigger one writes:

```
answer   → the writer. Strong, slow is fine.
light    → classify, plan searches, filter sources, titles, follow-ups. Fast and cheap.
rerank   → orders the surviving sources by relevance.
```

## Quickstart

```bash
export LIBRA_AUTH_TOKEN="$(openssl rand -hex 24)"
docker compose up --build          # UI + API on http://localhost:3001 (published on loopback only)
```

The same file also names a published image (`chakyiu/libra`), so a checkout is not required to
run it — pull the released image instead of building one:

```bash
export LIBRA_AUTH_TOKEN="$(openssl rand -hex 24)"
docker compose pull && docker compose up --no-build
```

At startup, if the entrypoint already runs as uid 10001, it skips ownership changes and starts Libra when `/data` is writable. Otherwise it repairs `/data` for uid 10001 as root, then drops privileges before starting Libra. This handles fresh and existing named volumes and writable bind mounts without a separate host-side chown step. On bind mounts, the root initialization path changes the host directory and its contents to uid/gid 10001. A root-owned bind mount must allow chown/chmod; when running as uid 10001, a restricted mount must already be writable by that uid. The entrypoint exits with a `/data`-specific error if it cannot proceed. For read-only or ownership-restricted mounts, make the host directory writable and owned by uid/gid 10001, or use a writable mount that permits the root initialization.

`LIBRA_IMAGE=chakyiu/libra:<tag> docker compose pull && LIBRA_IMAGE=chakyiu/libra:<tag> docker compose up --no-build`
pins a version other than the one in `docker-compose.yml`.

Compose requires an auth token and publishes port 3001 only on loopback. A fresh instance has no model
providers: open **`http://localhost:3001/settings/?tab=providers`**, add one (Ollama, OpenAI,
OpenRouter, Anthropic, Gemini or any OpenAI-compatible server), choose the chat and embedding models
it should use, and ask something. Opening that tab fetches each Ollama or OpenAI-compatible
provider’s full model list once and fills both pickers; **Fetch models** does the same on demand.
Anthropic and Gemini stay typed. Nothing else needs configuring — search works through the bundled SearxNG.

The database is one SQLite file at `$LIBRA_DATA_DIR/libra.db` — `/data/libra.db` in the image and
in Compose, `~/.local/share/libra/libra.db` on Linux when `LIBRA_DATA_DIR` is unset. Nothing else
moves it; settings live next to it in `$LIBRA_DATA_DIR/settings.json`.

### Without Docker

```bash
cp .env.example .env                # optional: search keys, Redis, ports
HOST=127.0.0.1 cargo run            # no token needed for local-only access

# front end development, hot reload, proxies /api to :3001
cd web && npm install && npm run dev    # http://localhost:3000
```

Build the UI first if `web/out` is missing: `cd web && npm run build`. Set `LIBRA_AUTH_TOKEN` to use
any non-loopback `HOST` (including the default `0.0.0.0`); Libra refuses to start otherwise.

Redis is optional. If `REDIS_URL` is unreachable the service logs a warning and runs with caching
disabled; `REDIS_DISABLED=1` skips the connection attempt entirely. SearxNG and every search key are
optional too — a provider is skipped when it has no key, is disabled, or returns nothing, and the
first provider that yields results wins.

### Optional Agent-Reach

An image built from this checkout includes [Agent-Reach v1.6.3](https://github.com/Panniantong/Agent-Reach/releases/tag/v1.6.3).
The published `chakyiu/libra` image stays on the last release until a later image ships this change.
For a native server, install the official release wheel with `uv` and Python 3.10 or newer
as the user running Libra. Do not install the similarly named PyPI project.

```sh
uv tool install 'https://github.com/Panniantong/Agent-Reach/releases/download/v1.6.3/agent_reach-1.6.3-py3-none-any.whl#sha256=41479c337b8e5536bce79390ef505f2c0dfaf4b45caec398865a7318313010f2'
uv tool install bilibili-cli==0.6.2   # supplies bili for public Bilibili search
```

Put both executables on the server’s `PATH` (or set `AGENT_REACH_BIN` to the absolute
path of `agent-reach`). No setup, login, browser profile or tokens are needed. The
browser talks only to Libra: Settings checks the CLI through `/api/search/agent-reach`,
and search and reading run on the server. In
**Settings → Search & sources**, turn on Agent-Reach and save. It starts off, and its
first enable adds `agent-reach` at the end of the Web order. Move that ID earlier
to prefer it. Turning it off skips discovery and reading but keeps its place.

When reached, this provider sends the search query to public web (Exa), YouTube,
GitHub and Bilibili search. V2EX has no native keyword search: Libra restricts a
web query to V2EX topics and uses the V2EX API reader. Web reads send public
URLs to Jina or Exa. Video results use descriptions and page text, not frame
analysis. Pasting a video link still uses the separate video pipeline. A missing
CLI or a failed search falls through to the next eligible provider. For a source
Agent-Reach found, Libra reads with that CLI first; a failed read uses Obscura,
or HTTP when Obscura is absent. Other pages keep the usual HTTP or Obscura read.
Duplicate URLs are dropped before numbering. Source cards and citation buttons keep
the discovery label, such as `YouTube via Agent-Reach`, even when a later reader
opens the page. Public services can rate-limit requests.

## Memory

Libra keeps a small memory store in the same SQLite file as your threads: `$LIBRA_DATA_DIR/libra.db`.
Each row is a title, a short body, and an embedding BLOB. Recall is in-process cosine search.
Nothing is synced to an account or a cloud store.

After a successful answer, Libra can save what is worth remembering. Later answers recall those
items while they are written. Memory never classifies the question, never plans searches, never
chooses widgets, and never leaves the host as a search query.

### Automatic summaries

Extraction runs only after the turn is stored as `done`. Stopped, failed, and given-up turns do
not save. The light model may write at most three items. Each item is a short summary — a label
such as `Reply language` and one or two sentences — not a transcript of the turn.

Preferences and standing facts are in scope: reply language, tone, units, timezone, environment,
tools, ongoing decisions, and an explicit “remember that …”. Trivia, one-off questions, web facts,
the model’s own claims, temporary task context, and secret-like text are not. If the question or
the answer looks like a credential, extraction saves nothing for that turn.

A later turn that changes the same preference updates the existing row instead of adding a
duplicate. Matching uses the extractor’s id, then a case-insensitive title, then a close embedding
match. The row keeps the origin it was first saved with: a **Manual** fact stays Manual, an
**Automatic** summary stays Automatic. New automatic rows are labelled Automatic. Pin, pause, and
the row id stay as they were. A paused row stays paused after an automatic update and stays out of
recall. Libra can still update a paused row when a later turn changes that preference.

Automatic titles and bodies are truncated to 60 and 500 characters. Extraction failure, a timeout,
or empty model output leaves the answer unchanged. Extraction runs on the server after the answer
is stored and does not stream the saved summaries. The ask waits for extraction, up to about
15 seconds, then sends Close. After that, **Memory** and `GET /api/memories` can show the new row.

Turn **Memory** off in the composer, or turn **Use saved memory** off in **Settings → Answering**,
and both recall and automatic saving pause. Asking about attached text documents pauses both as
well: the composer shows **Memory paused**, and the API skips recall and extraction even if
`use_memory` is omitted or `true`. Image-only turns keep the usual recall rule. A follow-up that
only rewrites the previous answer does not recall memory. Automator prompt jobs do not use memory.

Automatic saving uses the configured fast model. Libra does not decide from the provider URL
whether that model is local.

### Manual Remember

**Remember** on an answer, and the box on the Memory page, still save a Manual fact. Titles are at
most 60 characters and content at most 500; a manual save rejects anything over those limits.
Anything that looks like an API key, token, password, or similar secret is refused. Manual
Remember still works when automatic saving is paused.

### Recall

While an answer or a discussion report is written, Libra recalls enabled memories: pinned items
first, then the closest matches by cosine similarity, up to **Memories per answer** (1–10, default
5). Recalled items appear in the sources rail as `[M1]`, `[M2]`, tagged automatic or manual, and
the answer cites a memory it uses with that same tag. A recalled reply-language preference overrides
the usual “answer in the question’s language” rule unless this request names another language.
An unpinned preference that is unindexed, or that does not match this question, is not sent to the
writer, so it does not change the reply language. Search-query language still follows the current
question.

Without an embedding model you can still save and pin; relevance recall needs embeddings. Saving
and **Re-index** use the embedding model chosen in **Settings → Answering**.

### Edit and clear

**Memory** in the sidebar lists Automatic and Manual rows together. Filter by Automatic, Pinned,
or Paused, or search the text. Pin, pause, edit, or delete a row. An edit keeps the original
origin and uses the same 60/500 limits and secret refusal. **Clear all…** on that page, and
**Delete saved memory** under **Settings → Threads & data**, delete every memory, including
automatic summaries. Threads and uploaded files stay. Deleting a thread keeps its memories and
drops the source link.

## The Automator

Cron jobs Libra runs for itself, on the machine Libra runs on. The schedule loop lives in the Libra
process and every run is recorded, so the page says what ran, when, what it printed, and what it
answered. There are two kinds of job — a shell line in a throwaway microVM, or a saved question — and
you can describe either in one sentence instead of writing the cron expression.

<p align="center">
<img src="docs/screenshots/automator.png" alt="The Automator: a box to describe a job in one sentence, and three jobs each showing its next run and what its last run printed" width="1200">
</p>

### Say it in one sentence

Type a sentence into the Automator — *every weekday morning at 8 London time, tell me what changed in
the Rust release notes* — and its helper fills the job: name, kind, schedule, timezone, and what the
job should ask or run. It uses the **light** model, saves the job switched on, and lists every field
it had to guess, so you can fix what it got wrong with **Adjust** before the first run rather than
deleting it. A schedule it cannot read becomes 07:00 every day rather than an error, and a command
job says so out loud, because that line runs in a microVM on your server.

`POST /api/jobs/from-text` with `{text}` is the same call the box makes, so a script can do it too.
**By hand** opens the form with the same fields, **Edit** reopens a saved job, and **Run now** starts
a run outside its schedule.

### Two kinds of job

**A command job** runs one shell line inside a throwaway
[microsandbox](https://github.com/superradcompany/microsandbox) microVM. microsandbox deliberately has
no scheduler, so each run starts a fresh, disposable microVM (`msb run --name libra-<job> --replace
--memory 256M --max-duration 5m -- <image> -- sh -lc '<command>'`) and the timer lives here. Command
jobs need the `msb` CLI on the machine serving Libra:

```bash
curl -fsSL https://install.microsandbox.dev | sh   # macOS / Linux; needs /dev/kvm on Linux, Apple Silicon on macOS
# MSB_BIN=msb                                      # or an absolute path to the binary
```

**A prompt job** is a saved question and needs no extra binary: it calls the same answer pipeline the
UI uses, so the answer appears in the sidebar and the run links to it. A question is given **at least
five minutes** — a search-backed answer usually takes two to five — because a shorter wait only ever
reports a job that was going fine. If the wait does run out, the run is recorded as failed with what
it had so far, and the answer keeps running in the background into its thread, which the run still
links to.

**Prompt jobs queue behind each other.** While one question is in flight, another job's question waits,
saying `waiting for the model — Libra asks one question at a time` on its card, and its five minutes do
not start counting until it has the model. That is deliberate: Ollama serves one request at a time by
default and the free hosted keys rate-limit parallel ones, so two jobs due in the same minute used to
report a timeout for an answer that was only standing in the model's queue. A question still waiting
after fifteen minutes fails with that said, rather than being asked into a model nobody is answering.
If you would rather have two jobs answering at once, give the model more slots — `OLLAMA_NUM_PARALLEL=2`
for Ollama, or a second model in the pick list.

Each job shows its **last run** in the list — status, how long ago, exit code, the thread a prompt
job filed, and what it printed. Output is stored up to 20,000 characters and shown up to the first
700, with **Whole output** for the rest and **N earlier runs** for the history; a run that failed
shows its reason in a red rule above the output.

### Telling you when a run ends

A job's optional `notify_url` gets a JSON `POST` when a run ends — an ntfy topic works out of the box.

**Telegram tells you about every run at once.** In **Settings → Notifications** put a bot token from
[@BotFather](https://t.me/BotFather), send that bot `/start` once, press **Find my chat ID** — the bot
reads back the chats that have messaged it, because Telegram gives no way to look a chat number up —
and **Send a test** to prove it can post. Choose whether every finished run posts or only the ones that
went wrong (a timeout, a sandbox that never started, a non-zero exit). The message names the job,
the status, the exit code and the tail of the output. Keys can stay out of the settings file:

```bash
# TELEGRAM_BOT_TOKEN=123456789:AA…                  # or type it in Settings → Notifications
# TELEGRAM_CHAT_ID=-1001234567890                   # groups and channels need the bot added first
# TELEGRAM_API_URL=https://api.telegram.org         # a self-hosted Bot API server, if you run one
```

A notification that fails is a log line, never a failed run, and an unset token posts nothing.

### Command jobs inside a container

The scheduler and prompt jobs need nothing extra in Docker — they are part of the Libra process.
Command jobs are different: the image ships `msb`, but a microVM needs hardware virtualization, so the
container must be given the hypervisor device:

```yaml
services:
  libra:
    devices:
      - /dev/kvm:/dev/kvm        # Linux Docker Engine only
    volumes:
      - microsandbox-data:/home/libra/.microsandbox   # cached images survive restarts
```

The server and `msb` run as the unprivileged `libra` user (uid 10001) — microsandbox itself
needs no root. Coming from an older root-running image, the microsandbox cache volume stays
`root`-owned, so hand it over once:

```sh
docker compose run --rm --user 0 --entrypoint sh libra -c 'chown -R 10001:10001 /home/libra/.microsandbox'
```

The `/data` volume is prepared automatically by the container entrypoint.

What `msb` does need is read/write access to
`/dev/kvm`, which is usually `root:kvm` mode `0660`: pass the group through as well, or `msb`
reports `KVM access` as not read/write.

```yaml
    group_add:
      - kvm                      # or setfacl -m u:10001:rw /dev/kvm on the host
```

Check what a container can actually do with `docker compose exec libra /opt/microsandbox/bin/msb
doctor` — it reports the KVM device explicitly. Docker Desktop on macOS usually does not expose
`/dev/kvm` to its Linux VM at all, and nesting a microVM inside a VM is slow even when it works, so
on a Mac prefer running Libra with `cargo run` (microsandbox uses Apple's own Virtualization
Framework there). If a command job cannot start its VM, the run log says so
(`sandbox process exited (signal: 6 …)`) rather than pretending the job ran.

## Configuration

Everything in `.env.example` can also be changed at runtime from `/settings`. Precedence:

```
env vars  →  $LIBRA_DATA_DIR/settings.json  →  PUT /api/settings (live, no restart)
```

An empty or unset variable leaves the saved value alone. `.env.example` ships
`BRAVE_API_KEY=`, `EXA_API_KEY=`, `TAVILY_API_KEY=`, `FIRECRAWL_API_KEY=` and the Telegram pair
empty, so a key typed into Settings survives a restart; only a variable with a real value in it
takes precedence.

Settings are held in an `Arc<RwLock<Config>>`; a change swaps the `Arc` and each in-flight request
keeps the snapshot it started with. No subsystem rebuild, no restart. Model providers and the models
chosen from them are the exception — those come only from Settings, never from env vars.

On **Settings → Model providers**, each Ollama or OpenAI-compatible card has one **Fetch models**
button. Opening the tab does the same automatically for every such provider that has a base URL.
One fetch calls `POST /api/providers/models` once and shows that unsplit list in both the chat
picker and the embedding picker. You still choose chat ids and embedding ids separately; fetching
does not select models. Saved ids stay in a picker even when a later fetch omits them, and you can
still type comma-separated ids. A failed, empty, or timed-out fetch leaves both selections
unchanged. Anthropic and Gemini have no fetch button.

A provider on a LAN host with its own CA or a self-signed certificate needs that trust at the client,
or every call fails the handshake before it reaches the server. Both are env-only and read at startup:

```bash
# LIBRA_TLS_CA_FILE=/etc/libra/lan-ca.pem   # extra roots for a provider behind a private CA
# LIBRA_TLS_SKIP_VERIFY=1                   # accept any certificate, for a self-signed host you own
```

`LIBRA_TLS_CA_FILE` wants the CA's PEM bundle, with verification still on. `LIBRA_TLS_SKIP_VERIFY`
is the blunt one: it covers the whole outbound client (providers, embeddings, image generation), not
just the one host, so prefer the CA file wherever the server presents an ordinary leaf certificate.

Search fallback order is per kind (`WEB_SEARCH_ORDER`, `NEWS_SEARCH_ORDER`, `IMAGE_SEARCH_ORDER`,
`VIDEO_SEARCH_ORDER`). The Automator's own settings — `MSB_BIN`, `TELEGRAM_BOT_TOKEN`,
`TELEGRAM_CHAT_ID`, `TELEGRAM_API_URL` — are in [.env.example](.env.example) and explained under
[The Automator](#the-automator).

### Securing it

Out of the box Libra has no accounts and no login: it trusts whoever can reach the port. Two env
vars change that.

```bash
LIBRA_AUTH_TOKEN=$(openssl rand -hex 24)   # every /api request needs Authorization: Bearer <token>
LIBRA_ALLOWED_ORIGINS=                     # browser origins allowed to call /api cross-origin
```

With a token set, the UI shows an unlock screen once per browser and keeps the token in
`localStorage`. It is read from the environment only — never from `settings.json`, and never
returned by `GET /api/settings`. `/api/health` needs it too, so a locked instance leaks nothing
about your providers. With no token, Libra starts only when `HOST` is a literal loopback IP such as
`127.0.0.1` or `::1`; wildcard binds (`0.0.0.0` and `[::]`) require `LIBRA_AUTH_TOKEN`.

Compose binds `3001` to `127.0.0.1` by default and requires `LIBRA_AUTH_TOKEN`. To expose Libra to a
LAN or the internet, keep the token set, change the Compose port mapping to `3001:3001`, and put it
behind a TLS reverse proxy; never expose the port without authentication.

`LIBRA_ALLOWED_ORIGINS` is **empty by default**, which means same-origin only: the single-binary
deployment serves the UI and the API from one origin, so it needs no CORS at all, and the Next dev
server proxies `/api` server-side. List origins (`http://localhost:3000`) only if you split them,
and set `LIBRA_ALLOWED_ORIGINS=*` to go back to the wide-open development layer — on a trusted
network only.

One token guards the whole instance; there are no users. The static UI is always public — it is an
empty app shell, every route that reads or writes data lives under `/api`. Put TLS and any real
multi-user auth in front of it with a reverse proxy.

## HTTP API

| | |
|---|---|
| `POST /api/ask` | SSE stream. Body `{id, query, model, models:{answer,light,rerank}, depth:fast\|balance\|deep, mode:answer\|discussion, files:[id], message_history:[{role,content}], filters:{country,language,freshness,perplexity_site}, disabled_widgets:[], use_memory}`. `depth` defaults to balance, `mode` to answer. Omitted `use_memory` uses memory when **Use saved memory** is on; `false` skips recall and automatic saving for that turn. Attached text documents pause both even when `use_memory` is `true`. |
| `GET /api/chats` · `POST /api/chats` | list / create. Each chat includes `status`, the phase of its latest answer |
| `GET /api/chats/{id}` | `{chat, messages:[{id,role,content,blocks,files,status,error,model,elapsed_ms,created_at}]}` |
| `PATCH /api/chats/{id}` | rename `{title, emoji}` · `DELETE` removes it |
| `POST /api/chats/{id}/stop` | stop the answer in progress; the partial answer stays stored |
| `POST /api/chats/{id}/location` | browser fix `{latitude, longitude, timezone, denied}` while an ask is waiting |
| `POST /api/upload` | multipart `chatId` + `files[]` → `{files:[{id,name,chunks}]}` |
| `GET /api/memories?q=&kind=&status=` | `{memories, stats}`. `kind` is `fact` or `auto`. `status` is `all` (or empty), `pinned`, `paused`, `active`, `unindexed`, or `stale` |
| `POST /api/memories` | `{kind, title, content, pinned, source_chat_id, source_message_id}` → the saved row. Manual create accepts `fact` only. Title ≤ 60 characters, content ≤ 500; secrets are refused |
| `GET /api/memories/{id}` · `PATCH /api/memories/{id}` · `DELETE /api/memories/{id}` | read / patch `{title, content, pinned, enabled}` / delete. PATCH keeps the original `kind` |
| `DELETE /api/memories` | clear every memory, including automatic summaries → `{deleted}` |
| `POST /api/memories/reindex` | rebuild empty or stale embeddings with the current embedding model → `{reindexed, updated, total}`. Refused when no embedding model is set |
| `GET /api/search?q=&kind=web\|news\|images\|videos` | raw provider results (Redis cached) |
| `GET /api/search/agent-reach` | server CLI capability check, independent of enablement: `status` is `ready`, `missing` or `unknown` |
| `GET /api/suggestions?q=` | search autocomplete |
| `GET /api/discover?topic=tech\|finance\|art\|sports\|entertainment` | recent news for that topic; a story opens a thread that summarises its URL |
| `POST /api/generate/image` | `{prompt}` → base64 image (needs an image model) |
| `GET /api/stocks/{symbol}` | chart series for the stocks widget |
| `GET /api/jobs` · `POST /api/jobs` | list / create an Automator job `{name, kind: command\|prompt, cron, timezone, image, command, prompt, memory, max_duration_secs, notify_url, enabled}` — 5-field cron, normalized on save; `max_duration_secs` is clamped per kind (command 10–3600, prompt 300–3600) |
| `POST /api/jobs/from-text` | the Automator helper: `{text}` (one sentence) → `{job, why, notes}` — the light model fills the job, `notes` lists what it guessed, and the job is saved |
| `POST /api/notifications/telegram/chats` | `{bot_token}` → `{chats: [{id, title}]}` — the chats that have messaged this bot, newest first. A blank token uses the saved one |
| `POST /api/notifications/telegram/test` | `{bot_token, chat_id}` → `{sent: true}` — one message to prove the bot can post there |
| `GET /api/jobs/{id}` · `PUT /api/jobs/{id}` · `DELETE /api/jobs/{id}` | read / replace / remove a job |
| `POST /api/jobs/{id}/run` | start it now, outside its schedule |
| `GET /api/jobs/{id}/runs?limit=20` | run history: status, exit code, stdout, stderr, and `chat_id` for prompt jobs |
| `GET /api/settings` · `PUT /api/settings` | read / patch the whole config, applied hot |
| `POST /api/providers/models` | `{id, type, base_url, api_key}` → `{models: [id, …]}` — lists an OpenAI-compatible provider’s `/v1/models` as one unsplit list. Settings uses that list for both chat and embedding pickers. Blank URL or key uses the saved provider of that id. The key stays on this host |
| `GET /api/models` · `GET /api/health` | model ids · status + redis + providers |

SSE frames are `data: {...}` with `type`: `id` (chat id), `b` (block), `t` (reasoning delta),
`a` (answer text delta), `loc` (ask the browser for a location; `precise: true` means coordinates),
`c` (error), `e` (end). Blocks are `{type, message, data}` — `answered`, `widget`, `weather`,
`stocks`, `calculation`, `time`, `research`, `sources`, `references`, `images`, `videos`, `related`, `memory`, `message`.
A `sources` block is the candidate list so far (`data.web`, plus `data.step`: `search`, `filter`, `rerank`, or `read`). The sources rail uses the latest snapshot while retrieval is running. The later `references` block is the citation list.
Only `references.data.web` is numbered. Optional `provider` and `channel` identify discovery, not the reader. `data.links` holds uncited destinations and `data.terminal` can be `empty`, `failed`, `unavailable` or `unreadable` when retrieval ends without evidence.
A `memory` block lists the recalled items with `n`, `id`, `kind` (`fact` or `auto`), `title`, and `content`.

Every `/api` route rejects with `401` when `LIBRA_AUTH_TOKEN` is set and the bearer token is
missing or wrong.

The question is written to SQLite as soon as the ask starts, and the answer's phase (`search`,
`read`, `write`, then `done`, `stopped` or `error`), blocks and text are updated as they arrive.
Reloading the page restores that row immediately and keeps polling while the phase is still in
progress. A process restart marks any in-progress turn stopped, so a thread is never stuck on
"answering".

## Layout

```
src/
  main.rs            startup, config, graceful shutdown
  api.rs             axum router: /api/* + static UI
  config.rs          env + settings.json, hot-swappable SettingsHandle
  db.rs              sqlx pool, migrations, chats/messages/documents/chunks
  cache.rs           Redis wrapper; degrades to a no-op
  blocks.rs          the block protocol streamed to the UI
  llm/               openai-compatible, anthropic, gemini; SSE + JSON extraction
  search/            provider trait + 8 providers + fallback router with Redis cache
  memory.rs          extract short summaries, embed, recall; never used for search planning
  pipeline/          ask(): classify → widgets → plan → rounds → filter → rerank → read pages → answer (or report) → suggestions
  fetch.rs           read cited pages; Agent-Reach discoveries use that CLI first, then Obscura or HTTP
  automator/         cron schedules, the msb call that starts one microVM per run, run history, webhooks,
                     and a helper that turns one sentence into a saved job
  notify.rs          Telegram Bot API: announce a finished run, list the chats that messaged the bot, test send
  uploads/           text/pdf/docx/image extraction, chunking, embedding, cosine retrieval
  widgets/           calculator, currency (ECB rates), time, weather (Open-Meteo), stocks (Nasdaq)
  prompts/           every LLM prompt; all of them return strict JSON
web/                 Next.js app router + plain CSS from the design/ mockups (static export)
design/              static HTML mockups the UI was built from
desktop/             Tauri 2 window that opens a server URL (see desktop/README.md)
docker/              searxng settings
docs/releasing.md    how a release is cut (script, tag, Docker image)
```

## Development

```bash
cargo run                          # backend on :3001
cd web && npm run dev              # frontend on :3000, /api proxied to :3001
cargo test                         # prompts, JSON extraction, chunking, docx, config, widgets
```

Cutting a release (version bump, tag, Docker image) is in [docs/releasing.md](docs/releasing.md).

The whole pipeline can be exercised without a single API key:

```bash
python3 scripts/mock-llm.py &      # OpenAI-compatible stub on :8899
cargo run &                        # add a "mock" provider in Settings pointing at it
```

The stub answers every prompt with fixed JSON and streams a fake answer, which is enough to drive
classify → search → rerank → answer → suggestions end to end. It also answers the Automator helper,
so `POST /api/jobs/from-text` can be tried without a model of your own.

The screenshots in this README were taken that way: the real UI and the real pipeline, driven by a
stub OpenAI-compatible model (same trick as `scripts/mock-llm.py`, with different canned text) and a
stub SearxNG, so they do not depend on anyone's API keys. The answer text and the source list are
representative rather than real.

## Desktop app

`desktop/` is a Tauri 2 window that opens a libra server: type the URL of an
instance that already serves its own UI and the window becomes that instance. It
starts no server and keeps no libra data, so the page and the API stay on one
origin and the existing unlock flow works unchanged. Second launch focuses the
first window; the last URL is offered on the next start. Build with
`cd desktop && npm install && npm run build`.

## Known limits

- **Page reading stops at an interactive challenge.** Obscura covers JavaScript and basic TLS fingerprint checks. Cloudflare challenges, Datadome, Akamai Bot Manager, and CAPTCHAs still come back empty, and the answer falls back to the snippet. Without the `obscura` binary the reader is a plain HTTP fetch, which misses script-rendered pages.
- **One shared token, not users.** `LIBRA_AUTH_TOKEN` is a single secret for the whole instance: no accounts, no per-thread ownership, no session expiry. Everything else about who may reach the port is your reverse proxy's job.
- **Currency rates are the ECB's daily reference set.** About 30 currencies from Frankfurter, with ExchangeRate-API as a fallback for the rest; a pair neither lists renders no widget. Rates update once a day and are cached for 6 hours.
- **A discussion report is one pass per section.** The sections do not see each other's prose, only the outline, so a report reads as six good paragraphs rather than one argued piece. It also costs 4–6 answer-model calls instead of one.
- **A stuck reasoner is cut off, not fixed.** If the answer model repeats itself while thinking, the stream is stopped after a few cycles and the turn reports it — an endless trace used to burn the whole context and save an empty answer. The light-model calls (plan, filter, rerank) are bounded by a token cap instead, so a loop there costs one slow round and falls back.
- **Embedding search is brute-force cosine** over SQLite BLOBs. Fine up to a few thousand chunks, and for the small memory store.
- **Automatic memory depends on the light model.** A weak extractor can skip a preference or write a vague summary. Trivia and secrets are skipped by design; **Remember** still saves a Manual fact.
- **Command jobs only run where `msb` does.** microsandbox is beta: it needs KVM on Linux and Apple Silicon on macOS, so a container running Libra wants `/dev/kvm` passed through to schedule anything. Without the binary a job records an error run that says so, rather than pretending it ran.
- **A schedule comes back in the scheduler's own form.** You type `0 8 * * 1-5`; it is stored as `0 0 8 * * 2-6` — six fields, and weekdays counted the way the cron crate counts them, 1 = Sunday — and the job form shows the stored string. It round-trips, so editing a job never shifts the day again, but it is not what you typed.
- **A prompt run reports failure at its deadline while the answer carries on.** The run is recorded as failed with what had arrived by then, and the thread finishes in the background, so a later look can show a complete answer under a failed run. That is deliberate: the alternative was losing the thread entirely.
- **A self-signed certificate can still refuse verification even when you trust it.** If the server presents a certificate marked `CA:TRUE` as its own leaf — some small gateways generate one that way — rustls rejects the connection with `CaUsedAsEndEntity` before any CA bundle is consulted. Reissue the server a normal leaf certificate from a CA (then `LIBRA_TLS_CA_FILE` works), or set `LIBRA_TLS_SKIP_VERIFY=1` for that host.
- **The scheduler is a 20-second sweep**, not a realtime timer: a job fires within a tick of its minute. A restart delays one — it runs on the next tick after the server is back, but several missed occurrences collapse into a single run.

## Acknowledgements

Rebuilds the architecture and much of the behaviour of [Vane](https://github.com/ItzCrazyKns/Vane)
by ItzCrazyKns. Search by [SearxNG](https://github.com/searxng/searxng), weather by
[Open-Meteo](https://open-meteo.com/), stock quotes by Nasdaq's public endpoints.

## License

[MIT](LICENSE)
