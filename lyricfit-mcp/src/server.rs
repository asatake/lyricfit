//! MCP サーバー本体。ツールの定義と、同期の処理（`ops`）への橋渡しだけを持つ。

use std::sync::Arc;

use lyricfit_core::align::CheckResult;
use lyricfit_core::export::ExporterRegistry;
use lyricfit_core::lang::LyricsAnalyzer;
use lyricfit_core::melody::Melody;
use rmcp::handler::server::tool::ToolRouter;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ServerHandler, tool, tool_handler, tool_router};

use crate::ops;
use crate::params::{
    AnalyzeParams, CheckParams, ExportOutput, ExportParams, ListFormatsOutput, ListFormatsParams,
};

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<LyricsAnalyzer>();
    assert_send_sync::<ExporterRegistry>();
};

const INSTRUCTIONS: &str = "曲先（メロディ先行）の作詞を支援するツール群です。\
流れは、analyze_melody で MIDI をフレーズに分け、歌詞の行を作り、check_lyrics で音符に乗るかを確認し、\
違反を直して、export_alignment で書き出します。\
モーラ数・音節数・アクセントは自分で数えず、必ず check_lyrics の結果を使ってください。";

#[derive(Clone)]
pub struct LyricfitServer {
    analyzer: Arc<LyricsAnalyzer>,
    registry: Arc<ExporterRegistry>,
    tool_router: ToolRouter<Self>,
}

impl LyricfitServer {
    pub fn new() -> anyhow::Result<Self> {
        Ok(Self {
            analyzer: Arc::new(LyricsAnalyzer::new()?),
            registry: Arc::new(ExporterRegistry::with_builtin()),
            tool_router: Self::tool_router(),
        })
    }
}

/// 利用者が直せる失敗は、プロトコルエラーではなくツールの結果のエラーにする。
/// プロトコルエラーだとクライアントで本文が見えない。
fn tool_error(message: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message)])
}

/// 同期処理を専用スレッドで走らせる。歌詞解析と整列は CPU を使うため、非同期のワーカーを塞がない。
async fn run_blocking<T, F>(f: F) -> Result<T, CallToolResult>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    match tokio::task::spawn_blocking(f).await {
        Ok(result) => result.map_err(tool_error),
        Err(e) => Err(tool_error(format!(
            "サーバー内部のエラーで処理を完了できませんでした: {e}"
        ))),
    }
}

#[tool_router]
impl LyricfitServer {
    #[tool(
        description = "標準 MIDI ファイル（SMF）のボーカルのメロディを解析し、フレーズ（音符の並びと拍・小節の位置）に分けて返す。作詞の最初に呼ぶ。返ったフレーズの id を check_lyrics の lines[].phrase に使う。"
    )]
    async fn analyze_melody(
        &self,
        Parameters(params): Parameters<AnalyzeParams>,
    ) -> Result<Json<Melody>, CallToolResult> {
        run_blocking(move || ops::analyze(params)).await.map(Json)
    }

    #[tool(
        description = "歌詞の行をフレーズの音符に整列し、無理がないかを検証する。モーラ数・音節数・アクセントの判定はこのツールが行う。違反（位置・理由コード・日本語メッセージ）が返るので、直して再度呼ぶ。旋律は midi_path か melody のどちらか 1 つで渡す。must_include で歌詞に入れたい言葉を指定できる。"
    )]
    async fn check_lyrics(
        &self,
        Parameters(params): Parameters<CheckParams>,
    ) -> Result<Json<CheckResult>, CallToolResult> {
        let analyzer = Arc::clone(&self.analyzer);
        run_blocking(move || ops::check(&analyzer, params))
            .await
            .map(Json)
    }

    #[tool(
        description = "export_alignment で使える書き出し形式の一覧（id、対応する情報、形式ごとのオプションのスキーマ）を返す。"
    )]
    async fn list_export_formats(
        &self,
        Parameters(_): Parameters<ListFormatsParams>,
    ) -> Result<Json<ListFormatsOutput>, CallToolResult> {
        let registry = Arc::clone(&self.registry);
        run_blocking(move || Ok(ops::list_formats(&registry)))
            .await
            .map(Json)
    }

    #[tool(
        description = "check_lyrics と同じ入力で整列し、結果を指定の形式のファイルに書き出す。format は list_export_formats の id。既存のファイルは overwrite が true でないと上書きしない。必須フレーズ（must_include）は扱わない。"
    )]
    async fn export_alignment(
        &self,
        Parameters(params): Parameters<ExportParams>,
    ) -> Result<Json<ExportOutput>, CallToolResult> {
        let analyzer = Arc::clone(&self.analyzer);
        let registry = Arc::clone(&self.registry);
        run_blocking(move || ops::export(&analyzer, &registry, params))
            .await
            .map(Json)
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for LyricfitServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::from_build_env())
            .with_instructions(INSTRUCTIONS)
    }
}
