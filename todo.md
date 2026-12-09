NOT FOR AGENTS. HUMAN NOTES.

configuration for packages and plugins:
 - general
   - force_apply for individual files and/or manifests
   - respect names
   - namespacing(?)
   - SCHEMA
   - alternative formats?
   - patching rules - how should configs be merged, especially for lists
 - manifest plugins
   - optimized metadata fetching for Skip plugin?
 - file plugins
   - executable plugin
     - explicit enable
     - unpack mode?

---

 - wait manifest plugin
   - progress reports
   - invert generation - from crd to rust instead of rust to crd
 - improve logging
   - adopt tracing
   - integrate with systemd and stderr and var/log
 - refactor
   - adopt snafu for most errors
   - try dynamic/path-dependent errors in plugin interfaces?
   - replace anyhow with error-stack
   - try non-dyn way? - very low prio
   - search for shapeless-like crate? will help with plugin derivation for tuples
 - beautify output
   - use colored output
   - add tree-like progress bars
   - improve error messages
   - use unicode symbols for progress bars (and/or nerdfont)
   - use emojis for status indicators (and/or nerdfont)
 - configs
   - multiformat, main probably hocon, alternatives - json, toml, yaml
   - think about structure and overall architecture
 - cli
   - proper flags, modes, etc
   - proper error reporting
   - multi-mode output, automatic based on tty or not
---
tar, zip, etc
---
measure peak memory consumption
