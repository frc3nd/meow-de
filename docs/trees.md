# Project Trees

## Source tree

```text
meow-de/
├── assets/                              # artwork for the project
│   ├── logo.svg
│   ├── community.svg
│   ├── configs.svg
│   ├── docs.svg
│   ├── download.svg
│   ├── modules.svg
│   ├── roadmap.svg
│   ├── site.svg
│   └── support.svg
├── configs/                             # proposed configuration layout
│   ├── profiles/                        # profile settings, separate from themes
│   │   └── frc3nd/
│   │       ├── core.json
│   │       └── module.json
│   └── themes/                          # appearance settings
│       └── frc3nd.default/
│           └── module.json
├── core/                                # reserved for the meow-de core
│   └── .gitkeep
├── docs/
│   └── trees.md                         # this file
├── modules/
│   ├── frc3nd.dependency-provider/      # rust prototype module
│   │   ├── .gitignore
│   │   ├── Cargo.lock
│   │   ├── Cargo.toml
│   │   ├── module.json
│   │   ├── readme.md
│   │   └── src/
│   │       ├── core.rs
│   │       ├── distribution.rs
│   │       └── main.rs
│   └── frc3nd.example-module/           # unfinished module example
│       ├── module.json                  # module-card
│       └── readme.md                    # module readme
├── packaging/                           # reserved for distribution package recipes
│   └── .gitkeep
├── .gitignore
├── contributing.md
├── install.sh                           # installer placeholder
├── license
└── readme.md
```

## Process tree

No runtime processes have been implemented yet.

## Deployment tree

The installer does not deploy any files yet.