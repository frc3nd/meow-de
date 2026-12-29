<div align="center">
  <!-- <pre>
                                          █▄      
   ▄                                      ██      
   ███▄███▄ ▄█▀█▄ ▄███▄▀█▄ █▄ ██▀      ▄████ ▄█▀█▄
   ██ ██ ██ ██▄█▀ ██ ██ ██▄██▄██  ▀▀▀▀ ██ ██ ██▄█▀
  ▄██ ██ ▀█▄▀█▄▄▄▄▀███▀  ▀██▀██▀      ▄█▀███▄▀█▄▄▄ 
  </pre> -->
  <img src="./.assets/logo.svg" alt="meow-de" width="480">
  <p><b><i>Simplicity without sacrificing freedom.</i></b></p>

  <a href="./docs"><img src="./.assets/docs.svg" alt="Docs"></a>
  <a href="https://dev.frc3nd.xyz/donate/"><img src="./.assets/donate.svg" alt="Donate"></a>
  <a href="https://dev.frc3nd.xyz/projects/meow-de"><img src="./.assets/site.svg" alt="Site"></a>
</div>

## About

meow-de is an open-source modular platform for building, configuring, and extending Linux environments, providing a unified framework for interaction between independent software components.

The project aims to make Linux simpler and more intuitive while preserving freedom of choice, development, and customization.

meow-de does not impose a specific desktop environment, window manager, appearance, or set of applications. Users can build their own environment from scratch, install a preconfigured setup, or extend an existing environment with individual modules.

> [!WARNING]
> meow-de is an experimental project developed with the assistance of artificial intelligence and is currently in its early stages of development. No releases are available yet, and the project is not ready for general use. Its architecture, APIs, and functionality may change significantly.

## Compatibility

### Distributions

| Name | Status |
| --- | --- |
| CachyOS | Supported |
| Omarchy | Supported |

### Distribution families

| Name | Status |
| --- | --- |
| Arch | Not verified across the family |

### Window managers

| Name | Status |
| --- | --- |
| driftwm | Supported |
| Hyprland | Supported |

### Architectures

| Name | Status |
| --- | --- |
| `x86_64` | Not verified |

## Philosophy

- Freedom of choice and implementation.
- A minimal and independent core.
- Integration of existing software rather than mandatory replacement.
- No imposed components or technologies.
- Linux accessibility for users of all experience levels.
- Maximum customization without unnecessary complexity.

## Architecture

At the heart of meow-de is a minimal core written in Rust. It is responsible for module management, communication, dependency management, and logging.

All application-level functionality is implemented through independent modules. The core is not tied to any specific Linux distribution, window manager, or desktop environment.

## Modules

A module can be practically anything: a standalone application, a system utility, an adapter for third-party software, a library, a runtime, a graphical component, or even a single button.

Developers are free to choose their programming languages, technologies, and internal architecture. Modules can interact with each other, expose their own APIs, declare required and optional dependencies, and run within other modules.

The only fundamental requirement is compatibility with the core and adherence to the project's philosophy.

## Installation

Coming soon.

## License

[Mozilla Public License 2.0 (MPL-2.0)](license).
