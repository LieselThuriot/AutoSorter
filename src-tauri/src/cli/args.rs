use std::path::PathBuf;

use clap::{ArgAction, Args, Parser, Subcommand, ValueEnum};

use crate::domain::media::TargetKind;

#[derive(Debug, Parser)]
#[command(
    name = "autosorter",
    version,
    about = "Sorts media files into library folders"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Sort the given files and folders into the library.
    Sort(SortArgs),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum MediaType {
    Movie,
    Tv,
    Anime,
}

impl MediaType {
    pub fn target(self) -> TargetKind {
        match self {
            MediaType::Movie => TargetKind::Movie,
            MediaType::Tv => TargetKind::TvEpisode,
            MediaType::Anime => TargetKind::AnimeEpisode,
        }
    }
}

#[derive(Debug, Clone, Default, Args)]
pub struct SortArgs {
    /// Files or folders to sort.
    #[arg(required = true, value_name = "PATHS")]
    pub paths: Vec<PathBuf>,

    /// Show the plan without moving anything or updating MyList/MAL.
    #[arg(long)]
    pub dry_run: bool,

    /// Copy files instead of moving them.
    #[arg(long, conflicts_with = "move_files")]
    pub copy: bool,

    /// Move files instead of copying them.
    #[arg(long = "move", id = "move_files")]
    pub move_files: bool,

    /// Treat every file as this type.
    #[arg(long = "type", value_enum, value_name = "TYPE")]
    pub media_type: Option<MediaType>,

    /// Print only JSON on stdout.
    #[arg(long)]
    pub json: bool,

    /// More log output (repeatable).
    #[arg(short, long, action = ArgAction::Count, conflicts_with = "quiet")]
    pub verbose: u8,

    /// Only log errors.
    #[arg(short, long)]
    pub quiet: bool,

    /// Do not use AniDB for this run.
    #[arg(long)]
    pub no_anidb: bool,

    /// Do not update AniDB MyList or MyAnimeList for this run.
    #[arg(long)]
    pub no_mylist: bool,
}

impl SortArgs {
    /// Copy mode override, if any.
    pub fn copy_override(&self) -> Option<bool> {
        match (self.copy, self.move_files) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        }
    }

    pub fn log_filter(&self) -> &'static str {
        if self.quiet {
            return "error";
        }
        match self.verbose {
            0 => "warn",
            1 => "info",
            2 => "debug",
            _ => "trace",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::error::ErrorKind;

    fn parse(args: &[&str]) -> Result<SortArgs, clap::Error> {
        let cli = Cli::try_parse_from(std::iter::once("autosorter").chain(args.iter().copied()))?;
        let Command::Sort(a) = cli.command;
        Ok(a)
    }

    #[test]
    fn parses_flags() {
        let a = parse(&[
            "sort",
            "a.mkv",
            "dir",
            "--dry-run",
            "--copy",
            "--type",
            "anime",
            "--json",
            "-vv",
            "--no-anidb",
            "--no-mylist",
        ])
        .unwrap();
        assert_eq!(a.paths, vec![PathBuf::from("a.mkv"), PathBuf::from("dir")]);
        assert!(a.dry_run && a.json && a.no_anidb && a.no_mylist);
        assert_eq!(a.copy_override(), Some(true));
        assert_eq!(
            a.media_type.map(MediaType::target),
            Some(TargetKind::AnimeEpisode)
        );
        assert_eq!(a.log_filter(), "debug");
    }

    #[test]
    fn defaults() {
        let a = parse(&["sort", "x"]).unwrap();
        assert_eq!(a.copy_override(), None);
        assert_eq!(a.log_filter(), "warn");
        assert!(!a.dry_run);
        assert_eq!(
            parse(&["sort", "x", "--move"]).unwrap().copy_override(),
            Some(false)
        );
        assert_eq!(parse(&["sort", "x", "-q"]).unwrap().log_filter(), "error");
    }

    #[test]
    fn rejects_invalid() {
        assert_eq!(
            parse(&["sort"]).unwrap_err().kind(),
            ErrorKind::MissingRequiredArgument
        );
        assert_eq!(
            parse(&["sort", "x", "--copy", "--move"])
                .unwrap_err()
                .kind(),
            ErrorKind::ArgumentConflict
        );
        assert_eq!(
            parse(&["sort", "x", "--type", "music"]).unwrap_err().kind(),
            ErrorKind::InvalidValue
        );
        assert_eq!(
            parse(&["sort", "x", "-v", "-q"]).unwrap_err().kind(),
            ErrorKind::ArgumentConflict
        );
        assert_eq!(
            parse(&["--help"]).unwrap_err().kind(),
            ErrorKind::DisplayHelp
        );
        assert_eq!(
            parse(&["-V"]).unwrap_err().kind(),
            ErrorKind::DisplayVersion
        );
    }
}
