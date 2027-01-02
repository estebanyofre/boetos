# Boetos User Manual

> Versión en español: [MANUAL_USUARIO_ES.md](MANUAL_USUARIO_ES.md)

Boetos is your desktop assistant: an always-at-hand avatar and a chat panel. You ask it for things ("Leave it to me"), it coordinates its agents, uses tools, remembers what matters and lets you know when there is news.

## Contents

1. [Installation and first launch](#1-installation-and-first-launch)
2. [The avatar](#2-the-avatar)
3. [The panel and shortcuts](#3-the-panel-and-shortcuts)
4. [Talking to Boetos](#4-talking-to-boetos)
5. [Choosing the model: key or ChatGPT account](#5-choosing-the-model-key-or-chatgpt-account)
6. [Voice: dictation, active listening and spoken replies](#6-voice-dictation-active-listening-and-spoken-replies)
7. [Agents and activity](#7-agents-and-activity)
8. [Automations (cron and hooks)](#8-automations-cron-and-hooks)
9. [Projects](#9-projects)
10. [Memory](#10-memory)
11. [Skills](#11-skills)
12. [MCP servers](#12-mcp-servers)
13. [Model profiles](#13-model-profiles)
14. [Change review](#14-change-review)
15. [General settings: startup, size, limits and sounds](#15-general-settings-startup-size-limits-and-sounds)
16. [Privacy and security](#16-privacy-and-security)
17. [Shortcuts and environment variables](#17-shortcuts-and-environment-variables)
18. [Troubleshooting](#18-troubleshooting)

---

## 1. Installation and first launch

**Install.** Run the installer `Boetos_<version>_x64_es-ES.msi` (double-click). To uninstall, use Windows "Apps". If you build the app yourself, the installer is generated with `pwsh -File scripts\build-installer.ps1`. The installer wizard is in Spanish; the app can be used in Spanish or English.

**First launch.** A small welcome screen appears and closes by itself once the avatar and the panel are ready. Then you see the avatar on your desktop and a Boetos icon in the system tray.

**Before chatting** you must choose which model Boetos talks to: open the panel, go to **Settings** (the sliders icon) and fill in the **Conversation provider** tab ([section 5](#5-choosing-the-model-key-or-chatgpt-account)).

The app is **single-instance**: if it is already running, opening it again does not start a second copy.

## 2. The avatar

The avatar is a 2D robot that lives above your windows without getting in the way: it never takes focus and lets clicks pass through wherever it is not drawn.

- **Short click** on the avatar: opens the panel (the avatar reacts with a little startled jump).
- **Press and drag**: you pick it up and move it; when released it falls and lands.
- **Right click**: avatar menu (*Open panel*, *Move avatar* to a corner or the center, and *Hide avatar*).
- **Tray icon**: *Open panel*, *Show or hide avatar*, *Workflows*, *Move avatar* (to the corners or the center), *Avatar size* and *Quit Boetos*. It also shows the change review in progress and lets you cancel it.
- **Language**: Spanish or English, in **Settings › General**. It changes the windows, both menus, the system notifications and new approval cards right away; a card already shown keeps the language it was created in. The first time, Boetos follows your computer's language. The agent replies in the language you write to it in.
- **Appears and disappears with effects**: when the app opens it "materializes" with a flash; when it closes it fades away.

### What the avatar tells you

The avatar changes animation depending on what is happening:

| Animation | When |
|---|---|
| Idle / look | It is free; it follows your cursor with its eyes when you hover over it |
| Listening (waves at the sides) | The microphone is open |
| Thinking | The agent is reasoning about a reply |
| Typing / executing | It is writing the reply or working on a task |
| Tool (wrench and gear) | It is using a tool |
| Success / warning / error | It finished well, something needs a look, or it failed |
| Asleep | You have not interacted for a while |

When it delegates to another agent from the chat, the avatar shows what is going on: thinking (the other agent is planning), working, waiting for a tool and analyzing what came back.

- **Red microphone badge** (bottom right): clearly visible whenever the microphone is active. Click it to turn the microphone off.
- **Wake phrase heard**: the avatar makes a short reaction, a chime plays and it says "I'm listening to you".
- **Sounds and effects**: there are sounds when the animation changes and when it appears or disappears. Turn them off or adjust them in [Settings › General](#15-general-settings-startup-size-limits-and-sounds).

### Characters and themes

In **Settings › Avatar › Characters and themes** you pick the assistant you prefer. Each theme changes the character, the colors of the whole app, the effect it appears with at startup and the sound. Press the check mark to make it the **default**: the change shows immediately. Themes are folders: *Open themes folder* takes you to `themes` inside Boetos' data folder; there you can copy in a new theme, edit an existing `theme.json` (colors, effect, sound) or delete its folder, then press *Reload themes*. Built-in themes cannot be deleted; if one of yours has an error it is skipped and listed without affecting the others. The format is described in the [animation catalog](../ANIMATION_CATALOG.md#temas-de-personaje) (in Spanish).

**Settings › Avatar** also has a gallery with every animation and its description. With "reduced motion" enabled in your system, animations are simplified.

## 3. The panel and shortcuts

The panel is the chat window. It is always ready (pre-created), so it opens instantly.

- **Open/hide**: `Ctrl+Shift+Space` (on macOS `⌘+Shift+Space`), a click on the avatar, or *Open panel* in the tray. When it opens, the text field is ready to type.
- **Move the avatar to the center**: `Ctrl+Shift+Alt+Space`.
- **Dictate without opening anything (push-to-talk)**: hold `Ctrl+Shift+M`, speak and release to send.
- **Resize**: drag the edges and corners, or use the *Small / Normal / Large* buttons in Settings › General. The size is remembered.
- **Close**: the X in the header (it only hides the panel; the app keeps running).

At the top you have: *New conversation*, *Conversation history*, *Agent activity* (with a counter of what is going on), *Workflows* and *Settings*.

## 4. Talking to Boetos

Type in the bottom field and send with Enter or the send button. Boetos streams its reply (you can watch it write).

- **History**: the clock icon. You can **pin** important conversations, **rename** them with the pencil button, or delete them. When there are more than 25, use the arrows to change pages.
- **Find a chat**: type words into the history search and press Enter. “reunion” finds “reunión” in titles and messages; the start of a word is enough. Opening a message result takes you straight to that message.
- **Copy and export**: the button below a message copies it as Markdown; the button on a code block copies only its code. To save a full chat, choose **Export to Markdown** on its history row and confirm where to save it. The file includes authors and known dates. It leaves out saved keys and internal card data. If you typed sensitive information into the chat, review the file before sharing it.
- **Stop, try again, and regenerate**: if you stop a reply or it fails, Boetos saves the text it received and marks it incomplete. You can see it on your phone too; neither device reads it aloud. In the panel, **Try again** answers your latest question without posting it twice. **Regenerate** makes another version of a complete reply; use **Previous version** or **Next version** to browse them. If earlier attempts could not have made changes, Boetos answers again with its usual tools. If it may already have acted, it warns you first and the new attempt only generates text.
- **Several chats at once**: while one is replying you can open another and write there. In History, the one still working says “Thinking…” and the one that finished, “New reply”; a dot on the icon lets you know.
- **Reading further up**: if you scroll up while Boetos writes, the view stays where you are. The ↓ arrow takes you to the latest.
- **Listen to a reply**: under each reply there is a play ▶ button; it reads it aloud again (with the selected voice engine).
- **Formatted text**: replies show headings, lists, tables and code. Links and images appear as text with their address: nothing opens by itself.
- **Diagrams**: if the reply includes a Mermaid diagram, it is drawn once it has fully arrived. *Show code* and *Show diagram* switch between the two; if it cannot be drawn, the code stays. Ask for it like this: “show it to me as a Mermaid diagram”.
- **Tool notes**: when Boetos uses a tool (delegate, search memory, schedule something…) you see it as a separate pill, for example "List agents". It is information about what it did, not part of what it says; **it is not read aloud**.
- **Errors**: they appear inside the panel, never as pop-up windows.
- **Long tasks**: if the request is a task, you see it progress in the activity view and Boetos tells you when it ends. You can cancel it from the tray or the activity view: anything it handed to other agents stops too. Quitting Boetos stops everything; a workflow waiting for your answer is still waiting when you reopen it.

**Images.** Paste, drop or pick up to 4 images: you see them before sending and can remove them. They are sent without metadata (location included). You are warned if the chosen model does not accept images. The model only receives the ones in your last message: to have it look at an earlier one, select **Attach again**. They are deleted with the chat.

**The web.** Paste a public HTTP or HTTPS address and ask Boetos to read it. Reading
pages works without installation; local and private addresses are blocked. For keyword
search, enable JSON on your own **SearXNG** instance and enter its address in
**Settings › Web**. You can see which instance receives your queries, change it or turn
search off there. The query goes to that instance and its configured search engines.
In **Manual**, you see the exact query and instance before approving it. Other levels
treat it as a read. **Pages read** shows the addresses Boetos opened and read
successfully on desktop and phone. Boetos tells you if there are no results, the
network fails or a page cannot be read.

**Look at my screen.** The screen button opens the system picker: choose a monitor or a window, crop if you like and see exactly what will be attached. Nothing is sent until you send the message, and Boetos windows are left out of the capture. When Boetos needs to see something, it asks with a button in the chat: it cannot capture on its own, not even in Automatic. You can also attach photos to a message from the phone.

**Risk reviewer.** In Automatic, what looks dangerous (deleting a lot, changing permissions, sending data away) still asks for permission and says why. After three in a row the chat goes back to Semi-automatic. Settings shows what it reviewed and lets you turn off the model check. It can be wrong.

**Goals.** Below the message field, under “Goal”, write what you want and, optionally, how to tell it is done. Under “Limits and checks” you choose how much it may work and, in a project chat, a command that must pass. Boetos keeps going until it is met, hits a limit or gets stuck, and pauses if it needs your permission. Pause or cancel it from the PC or the phone.\n\n**Morning briefing.** Turn it on in Settings, under Automations: time, days and sources. It leaves up to five cards in a pinned chat; mark them useful or not and delete those preferences whenever you like. It only reads. What it gathers is sent to your chat provider.\n\n**Lessons.** Under “Memory”, below the message field, “Look for a lesson” proposes at most one way of working for next time; approve or undo it in the same chat. Under Skills you can edit them, restore an earlier version and turn on automatic review. It does not learn from chats with outside content.\n\n**Charts and forms.** Ask to “compare these plans in a chart” or “make a form to work out the instalment”. They are drawn in the chat, marked as agent content. Their buttons only write the message; you send it.\n\n**Interrupting.** With hands-free listening and headphones, talk over it and it stops: what you say is your next message. Settings > Voice can force or disable it. Spoken replies start with the first sentence.

**On the phone: photos and places.** Take a photo with the camera button in the chat. In the chat list, “Save where I am” creates a place; then choose “Remind me on arrival” or “on leaving”. They are not sent to the computer and work offline.

**Using the PC.** In Settings > System turn on “Use the PC” and authorize programs. Ask for example “type this in Notepad”: the avatar points at the element and, depending on the chat level, asks. To stop: Escape, move the mouse or “Stop”. It never touches passwords, banks, terminals or Windows prompts, and it is not available from the phone.

**Discover what to automate.** In Settings > System turn on “Observe my work”. It notes program and window title, encrypted, for 7 days, and shows what repeats. “See the request in the chat” only writes it: you send it if you want. Pause it from the tray; “Delete everything” leaves it as new.\n\n**Contacts.** In Settings > System enter your name and create an invitation; the other person pastes it and you both compare the code. By default they can do nothing: allow their messages or their times. You see everything before it leaves. If their computer is off it retries. You can cut the link at any time.

**Boetos browser.** Allow it in Settings > System. The agent opens pages in a separate browser you can see. To log in you type user and password in a card: they stay in Windows and the model never sees them. You do second factors, CAPTCHAs and payments in the window.

### When Boetos asks you questions

If it needs something to go on, it shows you **one to six questions**, one per step. Pick an option (or several, when allowed) or write your own under **Other answer**. You can use the keyboard: `1`–`9` picks, `Enter` continues and `Alt+←/→` moves back and forth.

At the end you see a **summary**: tap an answer to change it, then **Send answers** sends everything at once. Your choices are kept if you close the panel before sending. If you type another message instead of answering, the questions are dismissed and the conversation goes on.

### When it asks for permission

Below the text field you choose **when it asks for your permission** in that chat: **Manual** (always, even to read), **Semi-automatic** (reads without asking and asks before changing anything; the starting level) or **Automatic** (never asks). One exception: **sending to or inviting other people** (an email, an invitation) always asks, at any level, showing what is about to be sent, and cannot be allowed “always”; a workflow cannot do it. The change applies from the next action. In Settings › Agents you set the level for new chats and take back anything you always allowed. Use Automatic with care: outside text, such as a web page or an email, could make it act without your review.

## 5. Choosing the model: key or ChatGPT account

In **Settings › Conversation provider** you choose which model Boetos talks to. There are two ways to access it.

### With your ChatGPT account (no key)

It uses the models included in your ChatGPT plan.

1. Under **Family** choose **ChatGPT (your account)**.
2. Press **Continue with ChatGPT**. The browser opens: you sign in on OpenAI's site (your password never goes through Boetos), allow Boetos to use your plan and come back.
3. Pick one of the **Models** your account offers and press **Save provider**.

The conversation shows **Using ChatGPT plan**, with **Manage usage** to review and limit consumption in ChatGPT. When you reach the limit, Boetos tells you; it never switches to an API key on its own.

**Sign out** revokes access and deletes the session data; to use another account press **Use another account**. You can also disconnect Boetos in ChatGPT settings.

This option is an OpenAI preview: not every account or workspace allows it, and workflows cannot limit the length of the answer.

### With an API key

1. **Family**: OpenAI (API), Anthropic (API), Google Gemini, Ollama (local) or OpenAI-compatible.
2. **Base URL**: each family comes with its official one; you can change it (for example, your own server). *Restore the default URL* brings the official one back.
3. **Key**: paste it and save. It is stored **encrypted in your system's credential store** and is never shown again, not to you and not to the agent: you can replace it or delete it. Each family has its own key, and it is only sent to the address you saved it for. If you change the address, type the key for the new one; if you go back to the previous one without having replaced it, it keeps working.
4. **Model**: tap *Load provider models* to fetch the provider's list and pick one. If the provider does not answer, you can type the name by hand.
5. **Save provider**.

Claude can only be used with an API key: Anthropic does not allow other applications to use the Claude.ai sign-in.

## 6. Voice: dictation, active listening and spoken replies

In **Settings › Voice** you choose, separately, the **recognition** engine (speech to text) and the **synthesis** engine (text to speech). They are all interchangeable:

- **Cloud**: OpenAI and Gemini (they need a key, stored encrypted).
- **Local** (your voice is not sent anywhere): *whisper.cpp* and *faster-whisper* (you must point to the executable and model, or install `faster-whisper` in Python).
- **System (Windows)**: native recognition, no network or keys; needs the speech language installed in Windows (Settings › Time & language › Language & region).
- **Browser**: *Web Speech* (uses the recognition built into the web engine).
- **System voice** for synthesis.

After choosing, **Save**. You can also pick the voice language (Spanish or English).

### Three ways to talk to it

1. **Microphone button** (in the text field): starts dictating; tap it again to finish. What you dictate stays in the field so you can fix it before sending. With *write what I say as I speak* you see the text appear live.
2. **Active listening** (headphones button): Boetos listens continuously and only opens a message when it hears your **wake phrase** (default "hola boetos"). When it does, a chime plays, the avatar reacts and it says "I'm listening to you". What you say next is the message. It stays on even if you close the panel: you can keep talking and Boetos answers aloud. It only turns off when you tap the button again or click the red badge on the avatar; if a problem prevents it from going on (microphone permission, key), it tells you. It does not listen while it is thinking or speaking, and anything that needs your approval is decided in the panel. *With a cloud engine, everything you say while it is on is sent to that engine: a local engine is recommended.*
3. **Global push-to-talk**: hold `Ctrl+Shift+M` from any application, speak and release: the message is sent. If you release before the microphone has opened, nothing is sent. A dictation where nobody is heard (shortcut or button) closes by itself after 12 seconds.

### Sending on silence and spoken replies

- **Send automatically after N seconds of silence** (default 3; 0 = never send by itself).
- **Active-listening phrase**: can be changed (empty = no active listening).
- **Say "I'm listening to you"**: can be turned off.
- **Read replies aloud**: enable it in the Voice tab, or play a single reply with ▶.

While Boetos is speaking or replying it does not listen (so it does not hear itself).

## 7. Agents and activity

**Settings › Agents.** *Boetos* is the agent you talk to: it coordinates the others, hands them tasks and supervises them. You can:

- Change its **instructions**, its **model** (picked from the provider's list) and its maximum number of turns.
- Create specialized **sub-agents** (for example an "Investigator") with their own instructions and model. Boetos can create them too, including **temporary** ones for a single task: once they finish they leave the list, and what they did stays in Activity. When a result is going to be used in another step, the sub-agent has to cite where each claim came from (**S1**, **S2**…); what it did not read is marked “sin fuente” (no source), and if it cannot produce a valid result the run fails instead of handing it over.
- Choose the **approval in new chats** and take back anything **always allowed** ([when it asks for permission](#when-it-asks-for-permission)).

**Agent activity** (icon with a counter, at the top). It shows live runs: who started them, the goal, the state, the **tokens** used and the **step-by-step log**. “≈” means the number is approximate because the provider did not report everything. You can stop a run.

**Limits.** Each run and each reply has a maximum time and number of tokens (30 minutes and one million by default). If it goes over, it stops and tells you. It also stops by itself if it repeats the same action without progress. Change the limits in **Settings › General**.

Agents can also **notify you**: show a system notification, open a **new chat** with a message and, if needed, **say it aloud**.

## 8. Automations (cron and hooks)

**Settings › Automations.** There are two kinds:

- **Schedule**: wakes an agent at times you define.
- **Hook**: wakes it when something happens (`app_started`, `run_completed`, `run_failed`, `conversation_message`).

When creating a schedule you use the **cron writer**: choose the frequency (every N minutes, every hour, every day, Monday to Friday, one day of the week, one day of the month) and the time, or type the expression by hand. Below it you see **the next 3 firings**. Times are your computer's **local** time.

Cron format: 5 fields `minute hour day month weekday`, or 6 with **seconds first**.

| Expression | Meaning |
|---|---|
| `0 9 * * mon-fri` | Monday to Friday at 09:00 |
| `*/15 * * * *` | Every 15 minutes |
| `24 17 * * *` | Every day at 17:24 |
| `1 0 1 * * *` | Every day at 01:00:01 |
| `0 0 1 * *` | The 1st of every month at midnight |

It accepts `*`, lists (`1,15`), ranges (`1-5`), steps (`*/10`) and names (`mon`, `jan`). **Firings more frequent than every 60 seconds are not accepted.**

When a schedule finishes successfully, Boetos leaves the result in a **new chat** and shows a **system notification** (unless the agent already notified you itself). An hourly cap prevents bursts. Each automation has its own approval level: if it needs your permission, it notifies you and leaves the card in a chat, without holding up the rest. To change settings, MCP servers or workflows it always leaves one, even in Automatic.

Automations only run **while Boetos is open**: if the computer was off or suspended, a schedule's missed times are dropped.

### Automatic workflows

Besides agent schedules and hooks, Boetos can run **workflows** on their own, without spending the agent on every measurement. An **active** workflow fires like this:

- **On a schedule** (`trigger.schedule`): a cron expression in local time, as above. If the computer was off or suspended, the `catchup` policy decides: **drop** what was missed, **run once** on return, or **recover every** missed firing (with a cap).
- **Every so often** (`trigger.interval`): every N, counted from the last run.
- **When something changed** (`trigger.poll`): it measures a value every so often and only continues when the result changed (a different value, a new id, or a larger number or date). The first measurement on activation only stores the value, without notifying. You can require the change to hold for a while before firing (`for`): if it reverts sooner, nothing happens. If the workflow fails, the change is detected again at the next measurement.
- **When something happens** (`trigger.hook`): the same events as hooks, plus `workflow_finished` and `workflow_failed`, to chain workflows or react to a failure.

Automatic workflow firings have their own caps (per hour and simultaneous) and a switch to **pause all workflows**. They live in the **Workflows** window: the graph button in the panel bar, "Workflows" in the tray menu, or "View in the editor" on the card the agent proposes. It shows the list (status, who created it, last result and next run), the canvas with every step and its connections, the step list (for keyboard and screen reader use) and the JSON. Pick a run to see the path it took and, by selecting a step, what went in, what came out and whether it failed. You can also approve, activate, pause, run (with a dry run), delete or **import** a workflow by pasting its JSON: it stays a draft until you approve it. You can also create and edit them right there (see below).

The agent can also **build workflows for you** in the chat: it searches components, validates and dry-runs the graph, and proposes it in a card showing what triggers it, what it reads, what it writes, where it sends data, and which permissions it asks for. Nothing runs until you approve it, except in an Automatic chat. If it changes one that is already running, the current one keeps working while you decide.

**Permissions on approval.** If a workflow uses tools from an MCP server, you see them before activating it. Once active it can use them without asking each time, because it runs on its own. That permission applies **only to that workflow**, not to the agent; to cut it off, pause the workflow or disable the tool in Settings › MCP servers.

**A workflow that asks you.** A step can ask you to approve, fill in data, pick an option or fix a text. You get a notification and the run shows as **Waiting for you** under Runs: answer from the card in the panel's chat or from the workflows window; meanwhile the avatar raises its hand. If you don't answer within 24 hours (or the step's time limit) it expires without approving anything.

**Choosing the model.** In a step that asks the model, the **Model** list shows what your configured provider offers; "The configured one" keeps your usual model.

**A workflow that wakes up on its own.** Besides polling, a workflow can start with a **local webhook** (a program on your machine POSTs to `127.0.0.1:47821` with the workflow's token, which you generate in the window and is shown only once: copy it then) or a **watched folder** (it notices when a file appears, changes or is deleted inside the declared folders).

**Guides that servers ship.** Some MCP servers publish *skills*: usage instructions. The first time Boetos wants to use one, it shows a card with the server and its files; it is third-party text, so only approve skills from servers you trust. If the server changes it, you are asked again.

**Mail, files and the web in a workflow.** Ask Boetos to connect your Gmail: it uses Google's official server with read-only access. The card asks for the **Client ID** and **Client Secret** of your own OAuth client: create a **Desktop app** one with Google Cloud's [personal mode setup](https://console.cloud.google.com/auth/overview/personal?apis=ws,wsmcp&clientType=desktop&isAgent=true), leaving the AI agent option selected. When you approve, your browser opens and you have 5 minutes to sign in; if the session expires, ask Boetos to sign in again. With the `search_threads` tool enabled, the **New mail notice** template checks every 30 minutes and notifies you with a notification and by voice only when new mail arrived. File steps only work inside the folders the workflow declares, web steps only with the domains it declares, and none of that widens without your approving it again.

**No repeats.** A workflow can notify at most once per period, keep only what it has not seen before, compare two results or wait for something to finish. There are templates to summarize what lands in a folder and to announce what arrives through the local webhook.

**Clipboard and opening things.** A workflow can read or write the clipboard and open a page or an application, only if its permissions say so (you see it before approving). Copied text may hold private data.

**Viewing and editing workflows.** Open the workflows window from the panel, pick one from the list and press **Edit**. Add steps with **Add** (or Ctrl+K) by searching for a name, drag from one port to another to connect (Boetos refuses anything that would close a loop and tells you why) and fill in the parameters in the side panel. Example: a poll that counts unread mail, a condition that checks whether there is more than before, and a desktop notice. **Rehearse** runs everything as a dry run, with no effects; you can pin a step's output and use "Run up to here" or "Re-run from here". Every save creates a new draft version that you must approve, and if the edit widens what the workflow may read, write or send, it asks you to confirm. When the agent proposes changes, **See changes** shows what differs and you can approve or reject.

**When something fails, and limits.** On a failed, interrupted or cancelled run, **Retry from the failed step** resumes without repeating what was done (as long as the workflow didn't change). Below the list are the **global limits** for runs per hour and runs at once. For safety, text written by a model, a page or a file can't choose which path or address a step acts on.

## 9. Projects

**Settings › Projects.** A project is a working folder. Register the folders you want Boetos to be able to use.

**Project chats.** Pick the project below the chat box, or use **New chat in this project** in the tab. In that chat the agent reads the folder's `AGENTS.md` and can list, search, read and edit files and run commands there. The chat level decides when it asks you: in **Semi-automatic**, before writing or running; in **Automatic**, never. Files stay inside the folder, but **a command can do anything on your PC**.

Ask about a project and Boetos tells you its **git status** and which **files changed** in the last 15 minutes. It only looks: it changes nothing in the folder and runs no tools in it.

**Undoing changes.** A reply that touched files lists them; select one to see the difference, and **Undo** to put everything back (then **Redo**). If you changed one after the agent, it asks first: keep your changes or overwrite them. What a command did outside the folder (network, databases) or in generated folders such as `node_modules` or `target` is not undone, and a file over 10 MB is not copied. Copies are kept up to 30 days and 1 GB, and go away with the chat. The phone only shows the list.

## 10. Memory

**Chat memory.** To recover something you said earlier, try “Do you remember what I told you about the trip?” Keyword search runs on your computer with no download. **Settings › Memory › Download and enable semantic search** adds an approximately 30 MB model that then works offline. It can find paraphrases, though it may miss a match. **Recalled sources** shows the original chat and its date. On the desktop you can open the source message; on the phone you can open the chat if it is in the loaded list.

Open **Memory**, below the message field, to inspect a summary of the beginning once the chat is long, or to tick **Do not use this chat in others**. Deleting a chat removes its search entries and summary; answers already written remain. An external chat provider only receives excerpts and summaries if you explicitly allow it in **Settings › Memory**.

**Settings › Memory.** What Boetos remembers between conversations. Each memory has:

- a **category** (preference, fact, person, project, decision, procedure, other);
- a **lifetime**: at least 30 days, or forever;
- **relations** to other memories (they form a graph);
- the **source chat**, so you can see where it came from.

You can add, relate and delete. Boetos can also save, search and forget memories on its own when appropriate.

## 11. Skills

**Settings › Skills.** A skill is text with reusable instructions that Boetos adds to its guidelines. You can create them; agents can save new ones too, asking for permission according to the chat's level. Every agent uses an approved one unless you assign it to a [profile](#13-model-profiles): then only agents with that profile use it. They run nothing and grant no permissions.

If the model builds an action incorrectly, Boetos explains the failure and gives it up to two more attempts. Once it gets it right, what it learned is saved in a skill named “Cómo usar …”, and if it fails again that same skill is improved. The chat tells you when this happens; you can delete it at any time.

## 12. MCP servers

**Settings › MCP servers.** Connect MCP-protocol servers to give agents additional tools. You decide which servers the agent uses and which tools are enabled, and you can revoke it at any time.

> **On Windows, a new local server runs isolated:** it only sees its own folder, the program that runs it and the folders you allow. It can use the internet unless you turn that off, and it never reaches services on your own computer (`localhost`). Servers you added before this version still run **with your permissions and without isolation**: they can read and change your files and use the internet, whatever their tools claim. The same happens on macOS. Boetos controls when each tool is used, not what the program does inside. A remote one receives whatever the agent sends it.

**Change the isolation.** In Settings › MCP servers, each local server shows “Isolated” or “Not isolated”. Open it to allow internet and add folders: read only, or ones where it can also change and delete. You cannot allow a whole drive, your home folder or system folders. Saving applies the new permissions and removes the ones you took out right away; the mode applies the next time the server starts. If an isolated server does not respond, it may need internet or the folder where its own files are; if it still does not work, you can turn isolation off, but then it runs with all your permissions again.

### Asking the agent to change settings or add servers

You can tell it in the chat "lower the volume", "switch to Spanish" or "add the git server". In Manual and Semi-automatic it shows a card that says exactly what will happen; you can decide several in any order, even while it is still writing. In Automatic it does it directly. For example:

- changing the chat provider, model or address, or starting with the system;
- **adding or removing an MCP server** (the card shows the command that will run or the domain it connects to and, for an isolated local server, whether it uses internet and which folders it can see; asks for secret values: they never go through the model and are stored in the system keychain), with a "Let the agent use this server" checkbox;
- **using an MCP tool**: "Allow this time", "Always allow" or "Reject".

If something you approved fails, the card says "Could not apply" and why, and the agent is told too.

"Always" permissions and the server skills you approved are listed and revoked in **Settings › MCP servers › Agent permissions**; if the server changes the tool, the permission stops applying. The agent never touches your keys, its own approval level, history deletion or profiles. An unanswered card expires after 24 hours or when Boetos closes. You can also add a **remote** server (https address and optional token) from the same panel.

## 13. Model profiles

**Settings › Model profiles.** A profile groups provider, model and reasoning level, and you assign MCP servers and skills to it. There are predefined profiles and you can create your own, permanent or temporary; that needs an evaluated model. In **Settings › Agents** you can give each agent a profile: it runs with that profile's model and level, and Activity shows which one it used. The profile must belong to the same provider as the chat; otherwise, or if its model is no longer certified, the agent tells you and calls no model. The profile also decides what the agent uses: only the MCP servers assigned to it, and the skills assigned to it plus those you assigned to none. An agent without a profile uses the servers and skills of the **Fast** profile (where servers you add from the chat end up). An agent that Boetos creates inherits the profile of its creator. Note: if an agent may delegate, the delegated work uses the capabilities of the agent that receives it.

## 14. Change review

**Settings › Change review** (optional). Paste a code change (*diff*) and Boetos prepares a **summary with risks and references** to the lines. You can rate the result and export the case. It is not needed to chat.

## 15. General settings: startup, size, limits and sounds

**Settings › General** (the power icon):

- **Start Boetos with the system**: it opens when you sign in, so the avatar and automations are at hand.
- **Panel size**: *Small*, *Normal* or *Large*; or drag the edges.
- **Agent limits**: maximum time and tokens per run or reply.
- **History**: how much finished activity is kept. The default is *Keep everything*. If you choose a number of days, you see how much will be deleted and confirm it first; after that it repeats once a day. It never deletes the messages in your chats, memories, work in progress or the activity of pinned chats.
- **Sounds**: master switch and **volume**. When off, nothing makes a sound (including the listening chime). Turn them off if they bother you.

## 16. Privacy and security

- **Keys and tokens** (provider, voice, ChatGPT session): stored **encrypted in the system credential store**; never saved in the database and never shown again on screen. The agent cannot read them. Keep in mind that a local MCP server without isolation is a program running with your permissions: keep it isolated unless you need otherwise.
- **Your data** (conversations, memory, settings) lives on your computer. With a cloud engine, what you dictate or say is sent to that provider; with local engines it never leaves your computer.
- **You decide how much**: each chat has its [approval level](#when-it-asks-for-permission), there are time and token limits, and everything is recorded in the activity log.
- **What an agent can touch**: only what its actions, your workflows and the MCP servers you add give it. Local servers run [isolated on Windows; without isolation, with your permissions](#12-mcp-servers).
- The app log (`boetos.log`) does not store secrets or the content of your conversations.

### Access from your phone

In Settings > Phones you can let your own phone chat with Boetos. It is off by default. The Android app is the `.apk` file on the [releases page](https://github.com/estebanyofre/boetos/releases): download it on the phone (Android 11 or newer), open it and allow installing apps from that source. Use the same version as on the PC. In it you can dictate, listen to replies or talk hands-free, answer the agent's questions, change the chat's level and project, and approve what the agent asks for.

- To pair: turn access on, press “Pair a phone”, scan the QR with the app and accept only if the phone shows the same 6-digit number.
- For a reminder, ask the agent (“remind me tomorrow at 9 to run that errand”): it rings on the computer and on the phone. If you create it on the computer, open the app before that time so the phone picks it up. You can see them in **Activity** (and in the app, below the chats): there you cancel a pending one or dismiss a **missed** one, which is one that could not be shown, for instance because the computer was off for more than a day. A late notification shows the original time.
- The app uses the theme you pick on the computer (colors and character); press “refresh” if you changed it with the app open.
- The phone shows the chats grouped by project and opens new chats of one. Below the title you choose the chat's approval level and project.
- It can approve or reject the agent's actions and tool calls. What asks for keys or changes settings, servers or "always" permissions is decided on the computer.
- Be careful with an "Automatic" chat from the phone: nobody reviews what the agent does, and if the chat has a project it writes files and runs commands there without asking.
- It cannot write in a chat set to “Automatic”.
- The computer must be on with Boetos open.
- The connection is end-to-end encrypted. To find each other it uses the public iroh (n0) servers, which see IP addresses and data volume, not the content.
- If you lose the phone, press “Forget this phone”.

## 17. Shortcuts and environment variables

| Action | Windows | macOS |
|---|---|---|
| Open/hide the panel | `Ctrl+Shift+Space` | `⌘+Shift+Space` |
| Move the avatar to the center | `Ctrl+Shift+Alt+Space` | `⌘+Shift+Alt+Space` |
| Push-to-talk (hold) | `Ctrl+Shift+M` | `⌘+Shift+M` |

Change them in **Settings > General > Keyboard shortcuts**: select a shortcut and press the new combination, with Ctrl, Alt or ⌘/Windows, or a function key (Escape cancels). The change applies at once and is kept; **Remove** leaves it unset and **Default** restores the original. If the combination is taken or another action already uses it, you are told and the previous one stays. If one could not be turned on at startup, the panel says so.

The `BOETOS_PANEL_SHORTCUT`, `BOETOS_MOVE_SHORTCUT` and `BOETOS_TALK_SHORTCUT` variables override what you chose in Settings, which says so. Other variables: `BOETOS_LOG=error|warn|info|debug` (log level), `BOETOS_TRAY_ONLY=1` (start with the avatar hidden), `BOETOS_LAZY_PANEL=1` (create the panel on first use) and `BOETOS_DATA_DIR=<path>` (store data in another folder).

## 18. Troubleshooting

| Symptom | What to do |
|---|---|
| "You have not chosen a provider yet" | Complete Settings › Conversation provider (family, key and model) |
| Models do not load | Check the key and address; if the provider does not answer, type the model by hand |
| "The saved key belongs to another address" | The provider's address changed. Go back to the previous one or type the key for the new one in Settings › Conversation provider |
| No voice | Check Settings › Voice (engine and key) and your computer's volume. Avatar sounds are switched separately, in Settings › General |
| Microphone does not work | Grant the system microphone permission; try another recognition engine |
| Active listening does not react | Speak close to the microphone, check the wake phrase and prefer a local engine |
| A schedule "did nothing" | Check the cron and next firings; the result arrives as a new chat and a notification (the log uses **UTC** time) |
| A shortcut does not respond | Another application may be using that combination: pick another one in Settings > General |
| A second copy will not start | Expected: Boetos is single-instance |
| Something fails and you want to report it | Attach the log: `%LOCALAPPDATA%\app.boetos.desktop\logs\boetos.log` |
