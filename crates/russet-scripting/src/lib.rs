//! Photoshop-compatible ExtendScript (`.jsx`), UXP (`manifest.json` + `batchPlay`), and
//! Adobe `.8bf` Filter SDK (`FilterRecord` C ABI) plugin host for Russet.
//!
//! Zero C-runtime dependencies: compiles cleanly across all 6 Russet CI targets
//! (`macos-arm64`, `macos-x64`, `windows-x64`, `windows-arm64`, `linux-x64`, `linux-arm64`).

pub mod extendscript;
pub mod plugin_host;

pub use extendscript::{
    char_id_to_type_id, preprocess_includes, run_extendscript, run_extendscript_on_document,
    string_id_to_type_id, type_id_to_char_id, type_id_to_string_id, ScriptContext,
    ScriptExecutionReport, ScriptHostCallbacks, ScriptUiResult, ScriptUiWidget,
};
pub use plugin_host::{
    execute_filter_entrypoint_in_process, execute_native_8bf_file, run_native_8bf_worker_cli,
    FilterEntrypointFn, FilterRecord, PluginKind, PluginManager, PluginMetadata, PluginRunReport,
    UxpManifest, VPoint, VRect, NATIVE_8BF_WORKER_ARG,
};
