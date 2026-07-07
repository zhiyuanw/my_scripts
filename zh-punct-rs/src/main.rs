//! `zh-punct` 命令行入口:解析参数、读写文件、打印改动预览。

// `Context` / `with_context` 给底层错误补充“在哪一步失败”的语义。
// `Result` 是 anyhow 提供的统一返回类型别名,等价于 Result<T, anyhow::Error>。
use anyhow::{Context, Result};
// `Parser` 是 clap 的 derive 宏入口,让结构体自动变成命令行参数解析器。
use clap::Parser;
// `Path` 用于只读地引用路径,`PathBuf` 是拥有所有权、可存储可修改的路径类型。
use std::path::{Path, PathBuf};
// 真正的文本转换逻辑在库层,main 只负责调用它。
use zh_punct_rs::process;

/// 半角标点转中文全角(. , ; : ? ")
#[derive(Parser)]
// 自动把 crate 版本和文档注释里的简介接到 `--help` 输出里。
#[command(version, about)]
struct Cli {
    /// 待处理的 Markdown 文件
    // `required = true` 表示至少要传一个文件。
    #[arg(required = true)]
    files: Vec<PathBuf>,

    /// 写回文件(默认仅预览)
    // `--apply` 出现时为 true,不出现时为 false。
    #[arg(long)]
    apply: bool,

    /// 写回前生成 .bak 备份
    // `--backup` 只在真正写回时才有意义。
    #[arg(long)]
    backup: bool,

    /// 输出逐行 diff 明细
    // 默认只输出最终汇总,避免批量处理时刷出过多内容。
    #[arg(long, short)]
    verbose: bool,
}

/// 在原路径末尾追加 `.bak`,不经过有损的 UTF-8 转换。
fn backup_path(path: &Path) -> PathBuf {
    // 先拿到底层平台相关的 OsStr/OsString,避免路径必须先转成 UTF-8 字符串。
    let mut name = path.as_os_str().to_owned();
    // 直接在原路径字节表示后面追加 `.bak`。
    name.push(".bak");
    // 再包回 PathBuf 供文件系统 API 使用。
    PathBuf::from(name)
}

fn main() -> Result<()> {
    // 读取并解析命令行参数;解析失败时 clap 会自己打印帮助并退出。
    let cli = Cli::parse();
    // 统计所有文件累计发生了多少处改动。
    let mut total_changes = 0usize;

    // 逐个处理命令行传入的文件。
    for path in &cli.files {
        // 读取整个文件为 UTF-8 文本。
        let text = std::fs::read_to_string(path)
            // 只有出错时才构造这条上下文信息;`?` 会把错误直接向上返回。
            .with_context(|| format!("读取 {} 失败", path.display()))?;

        // 调用库层核心逻辑,拿到“转换后的全文 + 每一行的改动明细”。
        let conversion = process(&text);
        total_changes += conversion.changes.len();

        // 只有显式要求详细输出时,才打印逐行 diff 预览。
        if cli.verbose {
            for change in &conversion.changes {
                println!("{}:{}", path.display(), change.lineno);
                println!("  - {}", change.old);
                println!("  + {}", change.new);
            }
        }

        // 默认只预览;只有显式传 `--apply` 且确实有改动时才落盘。
        if cli.apply && !conversion.changes.is_empty() {
            if cli.backup {
                // 写回前把原文完整备份到同路径 `.bak` 文件。
                std::fs::write(backup_path(path), &text)
                    .with_context(|| format!("写入备份失败 {}.bak", path.display()))?;
            }
            // 再把转换后的全文覆盖写回原文件。
            std::fs::write(path, &conversion.text)
                .with_context(|| format!("写入失败 {}", path.display()))?;
        }
    }

    // 根据是否真正写回,决定最后汇总文案。
    let verb = if cli.apply {
        "已写回"
    } else {
        "预览(加 --apply 写回)"
    };
    println!(
        "\n{verb}:共 {total_changes} 处改动,涉及 {} 个文件",
        cli.files.len()
    );

    // `main -> Result<()>` 的成功返回值。
    Ok(())
}
