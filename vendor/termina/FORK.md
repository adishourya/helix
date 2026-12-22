termina 0.3.3 from crates.io, with one change for this fork: `parse_csi_mode`
(src/parse.rs) reports DECRPM replies for any mode as `DecPrivateMode::Unspecified(n)`
instead of dropping them, so helix can detect runeterm's scroll hints (mode 7701).
