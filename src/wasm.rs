use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn zip_replace_or_add_stored(
    zip_buf: Vec<u8>,
    file_name: &str,
    new_content: &[u8],
    mod_time: Option<u16>,
    mod_date: Option<u16>,
) -> Result<Vec<u8>, JsError> {
    crate::replace_or_add_stored(zip_buf, file_name, new_content, mod_time, mod_date)
        .map_err(|e| JsError::new(&e.to_string()))
}

#[wasm_bindgen]
pub fn zip_replace_or_add_multiple_stored(
    zip_buf: Vec<u8>,
    names: Vec<String>,
    contents: Vec<js_sys::Uint8Array>,
    mod_time: Option<u16>,
    mod_date: Option<u16>,
) -> Result<Vec<u8>, JsError> {
    let pairs: Vec<(String, Vec<u8>)> = names
        .into_iter()
        .zip(contents.into_iter().map(|a| a.to_vec()))
        .collect();
    let refs: Vec<(&str, &[u8])> = pairs
        .iter()
        .map(|(n, d)| (n.as_str(), d.as_slice()))
        .collect();
    crate::replace_or_add_multiple_stored(zip_buf, &refs, mod_time, mod_date)
        .map_err(|e| JsError::new(&e.to_string()))
}

#[cfg(feature = "wasm-opfs")]
mod opfs_api {
    use opfs::persistent::app_specific_dir;
    use opfs::{CreateWritableOptions, GetFileHandleOptions};
    use opfs::{DirectoryHandle as _, FileHandle as _, WritableFileStream as _};
    use wasm_bindgen::prelude::*;

    /// Replace or add a single entry in a ZIP stored in OPFS.
    /// Reads the file, modifies it in memory, writes it back.
    #[wasm_bindgen]
    pub async fn zip_replace_or_add_stored_opfs(
        filename: &str,
        entry_name: &str,
        content: &[u8],
        mod_time: Option<u16>,
        mod_date: Option<u16>,
    ) -> Result<(), JsError> {
        let root = app_specific_dir()
            .await
            .map_err(|e| JsError::new(&format!("opfs root: {e:?}")))?;

        let file_handle = root
            .get_file_handle_with_options(filename, &GetFileHandleOptions { create: false })
            .await
            .map_err(|e| JsError::new(&format!("open {filename}: {e:?}")))?;

        let zip_bytes = file_handle
            .read()
            .await
            .map_err(|e| JsError::new(&format!("read {filename}: {e:?}")))?;

        let result =
            crate::replace_or_add_stored(zip_bytes, entry_name, content, mod_time, mod_date)
                .map_err(|e| JsError::new(&e.to_string()))?;

        // ponytail: reopen for write; opfs crate requires fresh handle per writable stream
        let mut write_handle = root
            .get_file_handle_with_options(filename, &GetFileHandleOptions { create: false })
            .await
            .map_err(|e| JsError::new(&format!("open {filename} for write: {e:?}")))?;

        let mut stream = write_handle
            .create_writable_with_options(&CreateWritableOptions {
                keep_existing_data: false,
            })
            .await
            .map_err(|e| JsError::new(&format!("writable stream: {e:?}")))?;

        stream
            .write_at_cursor_pos(&result)
            .await
            .map_err(|e| JsError::new(&format!("write: {e:?}")))?;

        stream
            .close()
            .await
            .map_err(|e| JsError::new(&format!("close: {e:?}")))?;

        Ok(())
    }
}
