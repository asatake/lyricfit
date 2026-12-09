//! 曲先作詞のための、メロディと歌詞の解析・整列・検証のライブラリ。
//!
//! LLM にも MCP にも依存しない。MCP サーバーは `lyricfit-mcp` が担う。

pub mod lang;
pub mod melody;
