# Project Trees

## Source tree

```text
meow-de/
├── configs/                    # proposed configuration
│   ├── profiles/               # profiles settings (do not contain theme settings. detailed information will appear later)
│   │   └── frc3nd/             # profile name
│   │       ├── core.json       # core settings for this profile
│   │       └── module.json     # profile manifest
│   └── themes/                 # themes settings
│       └── frc3nd.default/     # theme name
│           └── module.json     # theme manifest
├── core/                       # desktop environment core
│   └── .gitkeep
├── docs/                       # documentation
│   └── trees.md             <- # Project Trees
├── modules/                    # desktop modules
│   └── .gitkeep
├── packaging/                  # distribution package recipes
│   └── .gitkeep
├── .ai-changes                 # record of AI file operations
├── .gitignore                  # Git exclusion rules
├── contributing.md             # contribution policy
├── install.sh                  # installation script
├── license                     # Mozilla Public License 2.0
└── readme.md                   # project overview and goals
```

`install.sh` and the JSON files are empty placeholders. Each `.gitkeep`
preserves an otherwise empty directory in Git.

## Process tree

No runtime processes have been implemented yet.

## Deployment tree

The installer does not deploy any files yet.
