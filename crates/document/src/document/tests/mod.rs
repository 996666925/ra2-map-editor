//! Document history, records, dialects, and packed data regressions.
use crate::{
    document::*,
    raw_ini::{PackedCodec, RawIni, lcw_encode, pack_lines},
};
use std::{collections::BTreeMap, sync::Arc};
use vera20k_core::{
    map::map_file,
    util::{base64::base64_decode, lcw, lzo},
};

use crate::test_support::{document, fixture};

fn numbered_document(section: &str, keys: &[&str]) -> MapDocument {
    let mut bytes = fixture();
    bytes.extend_from_slice(format!("\r\n[{section}]\r\n").as_bytes());
    let value = if section == "Smudge" {
        "CR1,2,2,0"
    } else {
        "Neutral,HTNK,256,2,2,0,Guard,None,0,-1,0,-1,1,1"
    };
    for key in keys {
        bytes.extend_from_slice(format!("{key}={value}\r\n").as_bytes());
    }
    let map = map_file::load_from_bytes(bytes.clone()).unwrap();
    MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap())
}

mod dialects;
mod history;
mod packed_formats;
mod records;
mod terrain;
