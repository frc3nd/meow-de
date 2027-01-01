> disclaimer: ai slop. this content was generated entirely by artificial intelligence and is not considered reviewed or approved by the developer until this notice is removed.

# meow-de

**Development is on hold indefinitely due to difficulties in my personal life.** I’ve collected the [architecture decisions and project notes in `.notes/`](.notes/readme.md) for anyone who wants to understand the project or pick it up later.

meow-de is an experimental project for building a Linux desktop out of independent modules. The idea is to start with the tools you already use and change one part at a time, whether that’s a panel, a system service, or a single button.

- **Keep your setup.** Choose your window manager, applications, and graphical toolkit. The core can run without a graphical session or any installed modules.
- **Reuse your settings.** Profiles keep behavior separate from appearance, so several setups can share a theme.
- **Build in your preferred language.** JSON manifests and a common D-Bus interface give independently written components a way to work together.
