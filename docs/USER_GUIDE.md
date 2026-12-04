# Local AI Harness 2: user guide

This guide is for anyone. You do not need to know anything about computers or AI to use the app. Words that may be new are explained the first time they appear, and there is a short list of them at the end.

## What the app is

Local AI Harness 2 is a chat app, like the AI chat sites you may know, with two differences:

- **It runs entirely on your Mac.** The AI is a file on your disk (a **model**: a large file of numbers that has learned to write text). Your messages are never sent to a company to be answered.
- **You can look inside it and change it.** After any answer you can open an **X-ray** that shows how the answer was made, and the **Controls** let you change how the app works. Nothing you change is permanent: every change can be undone.

The app chooses a model for every message by itself, so you never have to pick one. If you want to know why it chose one, or want it to choose differently, the X-ray and the Controls are where you look.

## First launch

1. Open **Local AI Harness 2**.
2. If this Mac already has the model the app recommends for it (for example downloaded by Local AI Harness version 1), the chat opens straight away. Otherwise the app shows the one model it recommends for this Mac, its download size and how much disk space you have. Press **Get started** to download it once. After that, chats work without the internet.
3. Type a message in the box at the bottom and press Return. Shift+Return starts a new line.

What to try first: ask "What is the capital of France?", then press **X-ray** under the answer.

## A tour of the screens

The list on the left has six screens. Each has a one-line description under its name.

### Chat

Talk with the AI. Under each answer you see a small label with the model that answered and how fast it wrote, plus buttons:

- **Thumbs up and thumbs down** teach the app which model you like for which kind of message. The ratings stay on your Mac.
- **Retry** (the circular arrows) writes a new answer. **Copy** copies the text.
- **X-ray** opens the X-ray for that answer (see the next section).

Above the message box, **Brain dials** lets you switch on a brain dial for this chat (see "Brain dials" below). When you have made assistants, an **Answering as** chooser appears there too, to switch the assistant for this chat. The paperclip attaches files.

The box at the bottom left shows this Mac: how much memory the AI may use, whether it is on battery, how warm it is and which model is loaded.

What to try first: send a message, then the same message again after changing something in Controls, and compare the two X-rays.

### Assistants

An **assistant** is a personality you build: a name, instructions ("Answer like a patient teacher"), a tone, memory notes, and examples of a question with the answer you would want. The app adds these to what the model reads before your message, so the model follows them. You can also choose a model for an assistant.

- Start from a ready-made one or start blank, then press **Try it** to see an answer before you save.
- **Memory notes** are short facts about you ("My name is Sam", "I live in Lisbon"), each with its own on or off switch. The model does not remember anything between chats by itself; these notes are how it knows them.
- New chats use your default assistant. You can switch assistant for any chat with the chooser under the message box.

What to try first: make an assistant with one instruction ("Always answer like a pirate"), one memory note ("My name is Sam") and two example questions with answers. Ask "What is my name?" with and without it.

### Controls

How the app picks a model and how the model writes. Nothing changes until you press **Save** at the bottom; until then the bar there lists your unsaved changes in plain words, with **Discard** to drop them.

- **What matters to you:** sliders for quality, speed, battery life and room for other apps. The live preview shows, for a few sample messages, which model would answer now and which would answer with your changes. "Pretend this Mac is" shows what would happen on a Mac with more or less memory.
- **Your rules:** "When my message mentions X, treat it as Y" (for example, treat anything that mentions "spreadsheet" as a coding question). A tester shows which rule a message would match.
- **Models:** always use a particular model for one kind of task, or never use a model. The app warns you when a model you choose cannot run on this Mac.
- **How it writes:** **creativity** (how adventurous the word choices are), **focus** and **variety** (how many unlikely words are allowed at all), **repetition**, **answer length**, **think first** (let the model write notes to itself before answering) and a **fixed seed** (the same message with the same settings then gets the same answer). Leave any of them on **Automatic** to use the standard setting. The **choice wheel** below them shows, on a real sentence, how these dials change the model's chances for the next word.
- **Safety and tools:** for each tool the AI can use (reading your shared folders, writing files, opening web pages), choose **ask**, **allow** or **never**. The switch "ask before going online after reading your files" is on from the start (see "Privacy").
- **Teams:** when the app may split a big task among helper AIs, and how many at most.
- **App settings** (the button at the bottom left, or Command and comma): downloading and removing models, shared folders, tool servers and the speed test.

What to try first: move **Speed** to the right and watch the preview before saving.

### Brain dials

Two tabs: **Your dials** and **Look inside (brain scan)**. Both are explained in their own sections below.

### Compare

Send the same message with two setups (model, assistant, brain dials) and see the answers side by side. "What differed" lists the differences, and each answer has its own **X-ray** button. The two answers are written one after the other, so a Mac with less memory never has to hold two models at once. Compare answers never use tools, so the setups are compared fairly.

What to try first: the same question with "Plain (no assistant)" on one side and your pirate assistant on the other.

### History

Every change you have saved, newest first, in plain words ("Changed creativity from Automatic to 0.9"), each with **Undo**. See "How to undo anything".

## Getting more models

The app starts with the one model it recommends for this Mac. You can add more in three ways.

**Download one from the list.** Open **App settings** (bottom left) or **Controls > Models**. Every model in the list shows its download size, its license and whether it fits this Mac ("too big for this Mac" when it does not). A model that is not on this Mac yet has a **Download** button. Press it to download; you can pause and carry on later, and the app checks your free disk space first. The X-ray and the Controls preview also offer **Get it** when a model you do not have would suit a message better.

**Add a model file you already have.** Press **Add your own model**, then **Choose a file...** and pick a model file (it ends in `.gguf`). Before adding anything, the app reads the file and tells you what it is, how much memory it needs while answering, and whether it fits this Mac. Give it a name and press **Add**. The file stays where it is: the app only remembers where it is, and removing the model from your list never deletes the file.

**Add one from a Hugging Face link.** In the same window, paste a link to a `.gguf` file on huggingface.co and press **Look it up**. The app shows the size and the license first. It downloads only after you tick the box that says you trust the source. Links to other websites are refused.

After adding a model, press **Test it**: the app loads it, asks it for one short sentence and measures how fast it writes on this Mac. Under **Manage this model** you can rename it, change its quality scores (the app uses them to decide when to pick it) and remove it. Added models can be picked automatically or pinned in Controls like any other.

## How to read an X-ray

Press **X-ray** under any answer. It opens on the right with five tabs. Each tab starts with one plain sentence; numbers and raw text sit behind **Show details**. The arrow keys move between tabs and Escape closes the X-ray.

1. **How it decided.** The nine steps the app took, from checking this Mac to writing the answer, and the model it chose with the reason ("Qwen 3.5 2B is the strongest model for chat that fits this Mac"). **Models it compared** lists every model it considered, its mark for each thing you care about (quality, speed, battery, room for other apps) and why each one lost (for example "not downloaded" or "too big for this Mac"). The memory part shows how the model, its working memory and the engine fit in this Mac's memory.
2. **What it was told.** The exact text the model read before writing, split into labeled parts: the app's instructions, your assistant, memory notes, examples, earlier messages, attached files and your message. Each part shows its size in **word pieces** (the model reads and writes in small pieces of words; "Unbelievably" is three pieces). It also shows how full the model's **working memory** was: the most text it can hold at once. The model remembers nothing between messages: this text is everything it was given for this answer. What it knows about the world, like where Paris is, comes from what it learned in training.
3. **Its notes.** When "think first" was on, the notes the model wrote to itself before answering. They are text it wrote, not a recording of how it works inside.
4. **Word by word.** Every word piece of the answer is shaded by how sure the model was when it wrote it: **very sure** (90% or more), **fairly sure** (60 to 90%), **unsure** (30 to 60%) and **guessing** (under 30%). Click a word to see the other words it almost wrote there, with their chances. Pick one (or type your own) and press **Rewrite from here**: the answer is written again from that point, next to the original, and the word you chose is marked as yours. A high percentage means the model expected the word, not that the statement is true. These are the model's own chances before your writing dials, so with high creativity the word actually written can be one it gave a lower chance.
5. **Brain scan (experimental).** See the next section.

What to look at first: in "How it decided", the sentence that says why the model won; in "Word by word", the words it was least sure of.

## The brain scan: what it shows and what it does not

A model works in **layers**: a stack of processing steps (24 in Qwen 3.5 2B, 32 in Qwen 3.5 9B). Each layer takes a long list of numbers from the layer below, changes them a little, and passes them up. Only after the last layer does the model pick a word.

The brain scan runs the model again on the same text and records, for one moment in the answer (you choose which word in **Look at**, then press **Run the brain scan**):

- **How much each layer changed the numbers** (a heat map: dark squares mean a big change).
- **What word the model would have written if it had stopped at that layer** (researchers call this a "logit lens"). You can watch a guess form: on Qwen 3.5 2B, for "The capital of France is", early layers guess meaningless fragments, and "Paris" first shows up around layer 20 of 24.

The scan of an answer reads the exact text the model read for that answer, so its last layer closely matches the chances shown in Word by word. On the **Brain dials** screen, **Look inside** scans any text you type, with an optional start of an answer.

What it does **not** show: thoughts, feelings, intentions or reasons. It measures the size of number changes and the guesses that fall out of them, nothing more. A big change does not mean a layer was "important", and a layer's guess is not something the model "thought". The scan takes a few seconds, longer for a big model, and the chat waits while it runs.

## Brain dials: what they really do

A **brain dial** pushes the model's internal numbers in a direction you define with examples, while it writes. You never change the instructions: the change happens inside the model.

How to make one, on the **Brain dials** screen:

1. Press **New brain dial** and start from a ready-made set (Cheerful, Formal, Concise, Confident, Simple words) or write your own.
2. Give two sets of example sentences: "more like these" (for Cheerful: happy sentences) and "less like these" (gloomy sentences).
3. Choose the model it is for. A dial works only with the model it was built for, because each model keeps its numbers in its own way.
4. The app builds the dial on this Mac. On Qwen 3.5 2B the build itself took under 2 seconds, plus the time to load the model; bigger models take longer. You can stop it; nothing is saved then.

The **test bench** answers one message three times with the same random seed: at minus your strength, at zero and at plus your strength, side by side. Only the dial differs.

Strength is how hard the dial pushes. Measured on Qwen 3.5 2B with a Cheerful versus Gloomy dial (`docs/brain-evidence/README.md`):

| Strength | What happened |
| --- | --- |
| +1 to +2 | Clearly more cheerful ("raindrops that sparkle like tiny gems") |
| +3 | Over the top, with party emoji |
| +4 | **Broken:** a row of emoji, then one emoji repeated |
| -1 to -2 | Clearly gloomier ("a gray, foggy nightmare") |
| -3 | Very gloomy, starting to wobble |
| -4 | **Broken:** a made-up word repeated |

So **1 to 2 (or -1 to -2) is the useful range** on this model; 3 is heavy and 4 breaks the text. Other models and other dials can need a different strength, which is why the test bench is there. Negative strengths push toward the "less like these" set.

What dials do **not** do: they do not retrain the model or change it on disk, they do not add facts, and they do not change your instructions. Switch a dial off and the model is exactly as before. Export and import do not carry brain dials to another Mac, because each dial is made for the models on the Mac that built it.

To use a dial: in a chat, press **Brain dials** above the message box and switch it on with a strength; or add it to an assistant; or try it in Compare.

## How to undo anything

- **Before saving:** the bar at the bottom of Controls and Assistants lists your unsaved changes. **Discard** drops them.
- **After saving:** open **History**. Every saved change is listed in plain words with **Undo**. Undoing is listed too, with **Redo**, so you can change your mind again.
- **Reset:** History can reset one section (for example only "How it writes") or **everything** to how the app started. Resetting everything is one entry in History with one Undo, so you can bring it all back at once.
- **Deleted brain dials:** the dial's file is kept for 30 days, so Undo in History brings back a dial that still works.
- **Export and import:** History can save all your settings to a file and load them from a file (for another Mac or a backup). Before an imported file changes anything, the app shows every change it would make, puts the ones that lower safety first with a warning (tools allowed to run without asking, the "ask before going online" switch turned off, a new default assistant), and shows imported instructions and memory notes in full. Import only files from people you trust.
- **What cannot be undone:** deleting a chat (the app asks first), and removing a downloaded model (you can download it again).

## How this app was checked

Besides about 550 automatic tests, the real app was clicked through by a script, `scripts/live-app-check.sh`, using the small Qwen 3.5 2B model. The app window opens and the script clicks and types in it the way a person would. It checks:

- sending a message and getting an answer;
- the five X-ray tabs: nine steps and the chosen model, prompt parts whose sizes add up, its notes, a confidence for every word;
- picking a word, choosing another and rewriting from there, with both versions kept;
- the brain scan (24 layers, a guess at each);
- building a brain dial from the Cheerful versus Gloomy starter and its test bench (three different answers);
- Compare with two setups;
- changing a priority, seeing the preview, saving, then finding the change in History and undoing it;
- an assistant that uses a memory note;
- adding the 2B file as your own model, testing it, removing it, and checking the file is still there;
- a Download button on a model that is not downloaded (not pressed).

The run on 4 December 2026 passed all 14 checks (the last one confirms the model file was still on disk after removing it from the list). The answers, the pictures of each screen and the details are in `docs/screenshots-v2/real-app/`: for example the 2B answered "Your cat is called Pepper." for the assistant with the memory note, and the brain scan showed 24 layers. The run found one real problem, now fixed: a model file chosen through a linked folder could not be added. You can repeat the check yourself with the screen unlocked: `scripts/live-app-check.sh` (it builds the app first and takes a few minutes).

## Privacy: everything stays on this Mac

- Your messages, the answers, your chats, assistants, memory notes, brain dials, ratings and settings are stored on this Mac only, in the app's own folder (`~/Library/Application Support/com.localaiharness.v2`). The app sends none of them anywhere.
- The models run on this Mac. Answering a message does not need the internet.
- The app goes online only when:
  - you press a button to **download a model** (from Hugging Face, a public model library; the app shows the size and license first);
  - a message asks for **research** and the AI uses its web tool to open web pages. Those pages' addresses leave your Mac, like any web visit. Once your files have been read or attached in a chat, the app **asks you first** before any web page is opened, so file contents do not quietly travel to a website through the web tool. A tool you set to **allow** yourself runs without asking;
  - you add a **tool server** yourself in App settings, which can do whatever that server does.
- The AI can only read folders you share with it, and it asks before writing files.
- Version 2 reads model files from version 1's folder when they are there (to save disk space), but never changes, adds or deletes anything in version 1's folder.

## Words used in the app

- **Model:** the AI itself, a large file of numbers on your disk that has learned to write text. Bigger models are usually better but slower and need more memory.
- **Word piece (token):** the small pieces of words a model reads and writes.
- **Working memory (context):** the most text a model can hold at once while answering.
- **Layer:** one processing step inside the model. Models have dozens, stacked.
- **Chance (probability):** how likely the model thought each possible next word was, from 0% to 100%.
- **Creativity (temperature), focus (top-p), variety (top-k, min-p):** dials that decide how the model picks among likely and unlikely words.
- **Seed:** a starting number for the random part of word picking. The same seed and settings give the same answer.
- **Brain dial (steering):** a push on the model's internal numbers in a direction defined by examples.
- **Logit lens:** the brain scan's way of asking "what word would come out if the model stopped at this layer?".
- **Helper agents (team):** extra AI workers that take parts of a big task, led by one main AI.
- **Tool:** something the AI may use besides writing, such as reading a file or opening a web page.
