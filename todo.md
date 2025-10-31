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

 - 1. wait manifest plugin
   - crd done
   - implement wait logic
   - do something about relative and file in general references
     - probably should accept context from app in plugin
     - method to generate manifests should probably be on context
     - context should have a way to exclude plugin
 - improve logging
   - adopt tracing
   - integrate with systemd and stderr and var/log
 - refactor
   - split away main service into separate file and refactor out kube apply logic
   - adopt snafu for most errors
   - try dynamic/path-dependent errors in plugin interfaces?
   - replace anyhow with error-stack
   - try non-dyn way? - very low prio
 - beautify output
   - use colored output
   - add progress bars
   - improve error messages
   - use unicode symbols for progress bars
   - use emojis for status indicators
---
tar, zip, etc
---
measure peak memory consumption
