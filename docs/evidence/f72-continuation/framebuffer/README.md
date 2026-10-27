# Framebuffer raster-phase old-source reproduction

This host-only fixture uses exact archived ABI, geometry, theme and framebuffer implementation bytes. The only modification is the appended fixture.rs test suffix. No mocks or production substitutions are used. Source Git blobs, SHA-256 values, unchanged-prefix identity, compiler identity, full commands and log hashes are recorded in result.json. The same fixture runs on all three revisions. Row-padding and tail canaries are checked before the decisive pixel assertion.

c121a59: exit 101, missing pixel (0,1), unchanged canary value 2781043260 versus packed red 255. Fixed 33810c0 and current 709fe09: exit 0, one exact selected test passes. Each selected test binary additionally compiles all existing source cfg(test) modules, but only the named appended test executes. Existing tests are neither edited nor classified as executed.

Commands in result.json run with cwd equal to the corresponding revision directory. Compiler outputs were removed after execution. Host RAM framebuffer behavior only; no MMIO or VM qualification.

Fresh edition-2021 attempt, matching the archived workspace edition. The separate earlier edition-2024 attempt is retained unchanged. All source/fixture/wrapper bytes remain identical across attempts.
