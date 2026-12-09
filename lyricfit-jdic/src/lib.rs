//! jpreprocess 0.17 用のビルド済み naist-jdic を、バイナリに埋め込んで返す。
//!
//! 辞書は作った版の jpreprocess でしか読めない。`lyricfit-core` の `jpreprocess` の版を変えるときは、
//! 辞書の差し替えと同時に行う。

use std::sync::Arc;

use lindera_dictionary::LinderaResult;
use lindera_dictionary::dictionary::Dictionary;
use lindera_dictionary::dictionary::character_definition::CharacterDefinition;
use lindera_dictionary::dictionary::connection_cost_matrix::ConnectionCostMatrix;
use lindera_dictionary::dictionary::metadata::Metadata;
use lindera_dictionary::dictionary::prefix_dictionary::PrefixDictionary;
use lindera_dictionary::dictionary::unknown_dictionary::UnknownDictionary;

macro_rules! dict_bytes {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/naist-jdic/", $name))
    };
}

const METADATA_DATA: &[u8] = dict_bytes!("metadata.json");
const CHAR_DEFINITION_DATA: &[u8] = dict_bytes!("char_def.bin");
const CONNECTION_DATA: &[u8] = dict_bytes!("matrix.mtx");
const DICT_TRIE: &[u8] = dict_bytes!("dict.trie");
const DICT_VALS: &[u8] = dict_bytes!("dict.vals");
const DICT_VALS_IDX: &[u8] = dict_bytes!("dict.valsidx");
const UNKNOWN_DATA: &[u8] = dict_bytes!("unk.bin");
const WORDS_IDX_DATA: &[u8] = dict_bytes!("dict.wordsidx");
const WORDS_DATA: &[u8] = dict_bytes!("dict.words");

/// 埋め込んだ辞書を読み込む。
pub fn load() -> LinderaResult<Dictionary> {
    Ok(Dictionary {
        metadata: Arc::new(Metadata::load(METADATA_DATA)?),
        prefix_dictionary: Arc::new(PrefixDictionary::load(
            DICT_TRIE,
            DICT_VALS_IDX,
            DICT_VALS,
            WORDS_IDX_DATA,
            WORDS_DATA,
        )?),
        connection_cost_matrix: Arc::new(ConnectionCostMatrix::load(CONNECTION_DATA)?),
        character_definition: Arc::new(CharacterDefinition::load(CHAR_DEFINITION_DATA)?),
        unknown_dictionary: Arc::new(UnknownDictionary::load(UNKNOWN_DATA)?),
    })
}
