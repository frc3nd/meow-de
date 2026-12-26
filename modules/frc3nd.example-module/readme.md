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
// mandatory variables

    "id": "",                                       // Unique module ID in the form <namespace>.<module-name>.
    "name": "",                                     // Human-readable module name.
    "description": "",                              // What the module does.

    "version": {"core": "", "module": ""},          // Core and module versions. The core version identifies which version of meow-de the module is compatible with.

    "people": {
        "authors": [],                              // Module authors.
        "maintainers": [],                          // People responsible for maintaining and developing the module.
        "contributors": []                          // People who have contributed to the module.
    },

    "license": "",                                  // License. Example values: "none", "inherit", "MPL-2.0", or "<path_to_file>".

    "compatibility": {                              // Entries within each list are alternatives (OR).
        "distro": [],                               // Linux distributions. Not necessary when supported by the entire family (OR)
        "distro_family": [],                        // Distribution families. (OR)
        "de": [],                                   // Desktop environments. (OR)
        "wm": [],                                   // Window managers. (OR)
        "architecture": []                          // CPU architectures for binaries. (OR)
    },

    "main": "",                                     // Main executable or script managed by the core.

// optional variables

    "dependencies": {
        "modules": {
            "required": [],                         // Required module IDs (AND). Use a nested array such as ["<req1>", "<req2>"] to list alternatives (OR).
            "optional": [],                         // Optional module IDs (OR).
            "conflicts": []                         // Module IDs that conflict with this module (OR).
        },
        "packages": []                              // System package dependencies. Users can install them through a provider or follow a package-manager-specific
    },                                              //     installation file supplied by the author. Nested lists can provide alternatives (OR) or specify names for 
                                                    //     different package managers.
    "config": {                                     // meow-de configuration.
        "profile": {},                              // Profile settings that define the environment.
        "theme": {}                                 // Theme settings that define its appearance.
    },

    "resources": {                                  // Optional limits. The core can terminate modules that repeatedly consume excessive resources.
        "cpu": "",                                  // CPU usage (% of one logical CPU).
        "memory": "",                               // RAM usage (MiB).
        "swap": "",                                 // Swap usage (MiB).
        "gpu": "",                                  // GPU usage (%).
        "vram": "",                                 // Video memory usage (MiB).
        "disk": "",                                 // Disk space usage (MiB).
        "disk_read": "",                            // Disk read throughput (MiB/s).
        "disk_write": "",                           // Disk write throughput (MiB/s).
        "network_rx": "",                           // Incoming network throughput (KiB/s).
        "network_tx": "",                           // Outgoing network throughput (KiB/s).
        "tasks": "",                                // Number of processes and threads.
        "file_descriptors": ""                      // Number of open file descriptors per process.
    },

    "permissions": {}                               // Permissions.
}
```
