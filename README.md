<p align="center">
  <img src="data/icons/hicolor/scalable/apps/io.github.moooossee.Moose.svg" alt="Moose app icon" width="128" height="128">
</p>

<h1 align="center">Moose</h1>

<p align="center">A simple home for your AI chats on Linux.</p>

Moose lets you chat with local AI models or an optional cloud provider in a native
GTK and libadwaita app. Download a local model, ask a question, or bring your own
files into the conversation.
Your chats and drafts are saved on your computer, so you can pick up where you left off.

<p align="center">
  <a href="data/screenshots/01-chat-folders.png"><img src="data/screenshots/01-chat-folders.png" alt="Chat folders and a formatted answer in Moose" width="800"></a>
</p>
<p align="center">
  <a href="data/screenshots/03-generated-image-preview.png"><img src="data/screenshots/03-generated-image-preview.png" alt="Locally generated artwork in the image viewer" width="392"></a>
  <a href="data/screenshots/04-text-recognition-models.png"><img src="data/screenshots/04-text-recognition-models.png" alt="Downloadable languages for local text recognition" width="392"></a>
</p>

## Install

[Get Moose on Flathub](https://flathub.org/apps/io.github.moooossee.Moose),
or install it from your terminal:

```sh
flatpak install flathub io.github.moooossee.Moose
```

## What you can do

- **Manage your models.** Browse and download models without leaving the app.
- **Chat with your files.** Attach images, PDFs, text files, Markdown, or code.
  Extract text from photos and scans on your computer.
- **Create images locally.** Generate, edit, and upscale images with downloadable models.
- **Create and find documents.** Make a PDF, spreadsheet, or presentation from a
  chat. Search your attachments and finished documents in Files.
- **Organize your chats.** Group chats in folders and see how much of the model's
  context is in use.
- **Read and rework answers.** View formatted code, math, and reasoning. Edit a
  message, retry an answer, or return to an earlier version.
- **Use tools in chat.** Search the web and run calculations with compatible models.
- **Come back later.** Drafts save automatically, and you can export your chats whenever you need them.
- **Choose your connection.** Use Ollama managed by Moose, an existing Ollama instance,
  Ollama Cloud, OpenRouter, Groq, OpenAI, Anthropic Claude, or Google Gemini.
- **Control what you share.** Local Only mode blocks remote inference, and remote
  chats ask permission before sharing messages or files. Cloud credentials are
  stored in your desktop keyring.


## Getting started

Open Moose and follow the setup steps. The Flatpak version can install and manage
Ollama for you. Choose a model, download it, and start chatting.

To ask about a file, use the attachment button, drop it into the chat, or paste a
screenshot. Use a vision model to ask about an image. For photos and scanned
PDFs, download the languages you need in **Preferences → Text Recognition**.

To create images, open **Create Image** and use **Image Models** to install the
local image engine and a model. You can also open an image from a chat or Files to edit it.

Chats and your document library are stored on your computer. Cloud and external
Ollama requests send the approved conversation context to the selected provider.

## Help translate

Help make Moose available in your language on
[Weblate](https://hosted.weblate.org/projects/moose/moose/). Choose an available
language and start translating.

If your language is not available, [request it in an issue](https://github.com/moooossee/moose/issues/new?template=language-request.yml).
A maintainer will review the request before adding the language to Weblate.

You can contribute directly from your browser. See the
[translation guidelines](CONTRIBUTING.md#translate-moose) for a few tips.

If you help translate or review Moose, we will add your name to the credits below
and on the [website](https://moooossee.github.io/docs/contributing/#translation-credits).
You can start with a few strings and come back whenever you have time.

### Translation credits

| Contributor | Language |
| --- | --- |
| [Moose](https://github.com/moooossee) | English (original text) |
| [David D](https://github.com/Dadu042) | French (France) |

## Build and run

### Flatpak

With Flatpak Builder installed and the Flathub remote added, run these commands
from the project folder:

```sh
flatpak run org.flatpak.Builder --user --install --install-deps-from=flathub --force-clean builddir io.github.moooossee.Moose.yml
flatpak run io.github.moooossee.Moose
```

### Native build

You will need Rust, Meson, GTK 4, libadwaita, GtkSourceView 5, SQLite with FTS5,
and Poppler's `pdftotext` tool. For local text recognition, install Tesseract and
Poppler's `pdftoppm` tool too.

```sh
meson setup builddir-native -Dgui=true
meson compile -C builddir-native
```

## License

Moose is free software, released under [GPL-3.0-or-later](LICENSE).

## Support Moose

If you enjoy Moose and would like to support its development, you can
[buy me a coffee on Ko-fi](https://ko-fi.com/mooosee).
Every contribution means a lot. Thank you!
