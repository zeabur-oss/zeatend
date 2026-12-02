---
default: patch
---

# Choose the K3s memory preset

`memory.preset` in the configuration sets the memory kept for K3s: `small`, `medium`, `large` or `custom`. `large` and `custom` set `MemoryHigh` on the `k3s` service to `kube-reserved`, and `GOMEMLIMIT` to 90% of that budget less what containerd uses. Without a preset, a host gets the same values as before. `zeatend doctor` reads the server's Go GC metrics, warns when `GOMEMLIMIT` holds the heap below twice its live objects, and names the preset that fits.
