> disclaimer: ai slop. this content was generated entirely by artificial intelligence and is not considered reviewed or approved by the developer until this notice is removed.

# module.json

> [!WARNING]
> This is draft documentation for the module manifest.

`module.json`, also called the module manifest, describes the module and tells the core how it should run.

When the core finds this file in a subdirectory of `modules/`, it renames the containing directory to match the `id` in the manifest. That directory then becomes the module's working directory.

Each module must have its own directory. The core ignores module files placed directly in `modules/`.

You can use nested directories to organize modules. For example:

```
modules/
├── surfaces/
│   └── frc3nd.settings-app/module.json
├── services/frc3nd/
│   ├── frc3nd.quickshell/module.json
│   └── frc3nd.networkmanager/module.json
└── frc3nd.example-module/module.json
```

The example below describes the supported fields, their possible values, and what they do.

```jsonc
{
    // CORE
    // Parameters supported by the core.
    // The config and access sections are optional.

    "id": "",                                           // Unique module identifier
    "version": {"core": "", "module": ""},              // Compatible core version, module version
    "main": "",                                         // Module entry point
    "config": {                                         // Module configuration directory. May be absent.
        "profile": {},                                  // Module configuration
        "theme": {}                                     // Module appearance configuration
    },
    "access": {                                         // Module access. May be absent
        "permissions": [],                              // Requested core permissions
        "subscriptions": []                             // Subscriptions to core events
    },
 

    // METADATA
    // Optional parameters supported by the core
    // for displaying module information in the TUI.

    "name": "",
    "description": "",

 
    // CUSTOM
    // Arbitrary developer-defined parameters.
    // The core does not interpret, validate, or manage
    // their semantics, but provides access to their values.
    // The following parameters are examples, not requirements.

    "license": "",

    "people": {
        "authors": [],
        "maintainers": [],
        "contributors": []
    },

    "dependencies": {
        "modules": {
            "required": [],
            "optional": [],
            "conflicts": []
        },
        "packages": []
    },

    "compatibility": {
        "distro": [],
        "distro_family": [],
        "de": [],
        "wm": [],
        "architecture": []
    },

    "resources": {
        "cpu": "",
        "memory": "",
        "swap": "",
        "gpu": "",
        "vram": "",
        "disk": "",
        "disk_read": "",
        "disk_write": "",
        "network_rx": "",
        "network_tx": "",
        "tasks": "",
        "file_descriptors": ""
    },

    "parameter": "value"
}
```