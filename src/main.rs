use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use kanji_app::{components, db, dict, idiom, items, koohii, llm, scene, server, voice, wanikani};
use std::path::PathBuf;

/// Personal kanji and vocabulary reviews.
#[derive(Parser)]
#[command(name = "kanji", version)]
struct Cli {
    /// Database file (default: kanji-app/kanji.db in your data folder)
    #[arg(long, global = true)]
    db: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Load the EDRDG dictionary files (replaces what was loaded before)
    ImportDict {
        /// JMdict_e.gz
        #[arg(long)]
        jmdict: Option<PathBuf>,
        /// kanjidic2.xml.gz
        #[arg(long)]
        kanjidic: Option<PathBuf>,
        /// kradfile; repeat for kradfile2
        #[arg(long)]
        krad: Vec<PathBuf>,
    },
    /// Import the folder made by export/export_wanikani.py
    ImportWanikani { folder: PathBuf },
    /// Import Kanji Koohii stories from a CSV file (see README)
    ImportKoohii {
        #[arg(required_unless_present = "remove")]
        file: Option<PathBuf>,
        /// Take all stories out again
        #[arg(long, conflicts_with = "file")]
        remove: bool,
    },
    /// Add a word from JMdict to your lessons
    Add {
        word: String,
        /// Pick this reading if the word has several
        #[arg(long)]
        reading: Option<String>,
        /// Example sentence
        #[arg(long, default_value = "")]
        context: String,
    },
    /// Add kanji to your lessons
    AddKanji {
        kanji: String,
        /// Also add their components
        #[arg(long)]
        components: bool,
    },
    /// Start the web app
    Serve {
        #[arg(long, default_value_t = 7878)]
        port: u16,
        /// Also allow other devices on this network (needs the printed key)
        #[arg(long)]
        lan: bool,
        /// Make a new key, signing out devices that used the old one
        #[arg(long, requires = "lan")]
        new_key: bool,
    },
    /// Have Claude write the mnemonics and example sentences that are missing
    /// (needs the `claude` command; uses your own Claude plan)
    Write {
        /// Stop after this many items
        #[arg(long, default_value_t = 100_000)]
        limit: i64,
        /// Rate the mnemonics that exist and write the forced ones again
        #[arg(long)]
        improve: bool,
        /// Replace example sentences that are harder than the JLPT level of their card
        #[arg(long)]
        level: bool,
        /// With --improve: only kanji, vocab, compound (words built from their kanji) or sound (other words)
        #[arg(long, default_value = "%")]
        kind: String,
        /// Batches written at the same time
        #[arg(long, default_value_t = 6)]
        jobs: usize,
    },
    /// Have Claude draw a scene for every kanji and built word that has none for its mnemonic
    Draw {
        /// Stop after this many kanji
        #[arg(long, default_value_t = 100_000)]
        limit: usize,
        /// Only these kanji, for example 休明, or words, for example 明日,交通
        #[arg(long, default_value = "")]
        only: String,
        /// Draw them again, also if they have a scene
        #[arg(long)]
        again: bool,
        /// Batches drawn at the same time
        #[arg(long, default_value_t = 6)]
        jobs: usize,
    },
    /// Have Claude pick a common idiom from the dictionary for kanji that have one
    Idioms {
        /// Stop after this many kanji
        #[arg(long, default_value_t = 100_000)]
        limit: usize,
        /// Batches at the same time
        #[arg(long, default_value_t = 4)]
        jobs: usize,
    },
    /// Make speech clips with Kokoro for everything that has none
    Voice {
        /// Stop after this many clips
        #[arg(long, default_value_t = 100_000)]
        limit: usize,
        /// Speakers at the same time (about 1 GB of memory each)
        #[arg(long, default_value_t = 1)]
        jobs: usize,
    },
    /// Copy the database to a new file (safe while the app is running)
    Backup { file: PathBuf },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let path = cli.db.unwrap_or_else(db::default_path);
    let mut conn = db::open(&path).with_context(|| format!("opening {}", path.display()))?;
    match cli.cmd {
        Cmd::ImportDict {
            jmdict,
            kanjidic,
            krad,
        } => {
            if jmdict.is_none() && kanjidic.is_none() && krad.is_empty() {
                bail!("give at least one of --jmdict, --kanjidic, --krad (see README for download links)");
            }
            for f in jmdict.iter().chain(&kanjidic).chain(&krad) {
                if !f.is_file() {
                    bail!("{} not found; see README for download links", f.display());
                }
            }
            if let Some(f) = jmdict {
                println!("JMdict: {} words", dict::import_jmdict(&mut conn, &f)?);
            }
            if let Some(f) = kanjidic {
                println!("KANJIDIC2: {} kanji", dict::import_kanjidic(&mut conn, &f)?);
            }
            if !krad.is_empty() {
                let files: Vec<_> = krad.iter().map(|p| p.as_path()).collect();
                println!(
                    "KRADFILE: {} kanji",
                    dict::import_kradfile(&mut conn, &files)?
                );
            }
        }
        Cmd::ImportWanikani { folder } => {
            println!("{}", wanikani::import(&mut conn, &folder, db::now())?)
        }
        Cmd::ImportKoohii { file, .. } => match file {
            Some(file) => {
                let (stories, kanji) = koohii::import(&mut conn, &file)?;
                println!("{stories} stories for {kanji} kanji");
            }
            None => {
                koohii::store(&mut conn, &[], "")?;
                println!("removed");
            }
        },
        Cmd::Add {
            word,
            reading,
            context,
        } => {
            let entry = dict::best_entry(&conn, &word, reading.as_deref())?
                .with_context(|| format!("{word} is not in JMdict (have you run import-dict?)"))?;
            let reading = match reading {
                Some(r) => r,
                None => entry
                    .readings_for(&word)
                    .first()
                    .cloned()
                    .unwrap_or_default(),
            };
            let (item, new) =
                items::add_vocab(&conn, &entry, &word, &reading, &context, db::now())?;
            let state = if new { "added" } else { "already there" };
            println!(
                "{state}: {} {} {}",
                item.characters,
                item.reading,
                item.meanings.join("; ")
            );
        }
        Cmd::AddKanji {
            kanji,
            components: with_components,
        } => {
            let list = items::kanji_in(&kanji);
            if list.is_empty() {
                bail!("no kanji in {kanji:?}");
            }
            for (item, new) in items::add_kanji(&mut conn, &list, with_components, db::now())? {
                let state = if new { "added" } else { "already there" };
                println!(
                    "{state}: {} {} {}",
                    item.kind,
                    item.characters,
                    item.meanings.join("; ")
                );
            }
        }
        Cmd::Serve { port, lan, new_key } => {
            tokio::runtime::Runtime::new()?.block_on(server::serve(conn, port, lan, new_key))?
        }
        Cmd::Voice { limit, jobs } => {
            let done = voice::fill(&conn, limit, jobs, |line| println!("{line}"))?;
            let (done, total) = done.context("Kokoro isn't set up; run voice/setup.sh first")?;
            println!("made {done} of {total} clips");
        }
        Cmd::Write {
            limit,
            improve,
            level,
            kind,
            jobs,
        } => {
            let llm = llm::Llm::find().context(
                "the claude command isn't installed; see https://claude.com/claude-code",
            )?;
            components::fill_missing(&conn)?;
            if level {
                let (looked, hard, new) = llm::level(&conn, &llm, limit, jobs)?;
                println!("{looked} rated, {hard} were too hard, {new} new sentences");
                return Ok(());
            }
            if improve {
                let (rated, weak, better) = llm::improve(&conn, &llm, limit, &kind, jobs)?;
                println!("{rated} rated, {weak} were forced, {better} are better now");
                return Ok(());
            }
            let (done, total) = llm::write_all(&conn, &llm, limit, jobs)?;
            println!("wrote {done} of {total}");
            if done < total {
                bail!("{} items are left; run it again", total - done);
            }
        }
        Cmd::Draw {
            limit,
            only,
            again,
            jobs,
        } => {
            let llm = llm::Llm::find().context(
                "the claude command isn't installed; see https://claude.com/claude-code",
            )?;
            let (done, total) = scene::draw(&conn, &llm, limit, jobs, &only, again)?;
            println!("drew {done} of {total}");
        }
        Cmd::Idioms { limit, jobs } => {
            let llm = llm::Llm::find().context(
                "the claude command isn't installed; see https://claude.com/claude-code",
            )?;
            let (done, looked) = idiom::fill(&conn, &llm, limit, jobs)?;
            println!("{done} of {looked} kanji have an idiom");
        }
        Cmd::Backup { file } => {
            if file.exists() {
                bail!("{} already exists; choose a new file name", file.display());
            }
            conn.execute("VACUUM INTO ?1", [file.to_string_lossy()])?;
            println!("saved {}", file.display());
        }
    }
    Ok(())
}
