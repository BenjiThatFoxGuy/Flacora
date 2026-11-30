//! Command-line adapter for the explicitly supported built-in yt-dlp providers.

use std::path::PathBuf;

pub(crate) fn executable() -> Option<PathBuf> {
    let name = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|directory| directory.join(name))
        .find(|file| file.is_file())
        .and_then(|file| std::path::absolute(file).ok())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    SoundCloud,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Track,
    Share,
}

impl Provider {
    pub const ALL: [Self; 1] = [Self::SoundCloud];

    pub fn id(self) -> &'static str {
        match self {
            Self::SoundCloud => "builtin:soundcloud",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::SoundCloud => "SoundCloud (built-in)",
        }
    }

    pub fn link(self, host: &str, path: &str) -> Option<Link> {
        let parts: Vec<_> = path.trim_end_matches('/').strip_prefix('/')?.split('/').collect();
        match (self, host, parts.as_slice()) {
            (Self::SoundCloud, "on.soundcloud.com", [code]) if !code.is_empty() => Some(Link::Share),
            (Self::SoundCloud, "soundcloud.com" | "www.soundcloud.com" | "m.soundcloud.com", [artist, track] | [artist, track, _])
                if !artist.is_empty() && !track.is_empty()
                    && !matches!(*track, "sets" | "albums" | "tracks" | "likes" | "reposts" | "spotlight" | "comments")
                    && (*artist != "stations")
                    && parts.get(2).is_none_or(|token| token.starts_with("s-")) => Some(Link::Track),
            _ => None,
        }
    }

    pub fn args(self, url: &str) -> Vec<String> {
        let extractor = match self {
            Self::SoundCloud => "soundcloud",
        };
        [
            "--ignore-config",
            "--no-plugin-dirs",
            "--use-extractors", extractor,
            "--no-playlist",
            "--socket-timeout", "20",
            "--no-simulate",
            // Do not save a subscription-only track's sample as if it were the whole track.
            "--format", "bestaudio[format_id!$=_preview]",
            "--extract-audio", "--audio-format", "best",
            "--embed-metadata", "--no-embed-info-json", "--embed-thumbnail",
            "--parse-metadata", "%(artist,artists,creator,creators,uploader,uploader_id|)l:(?P<flacora_artist>.+)",
            // Empty ordinary fields skip the tag write, preserving tags already in the audio.
            "--parse-metadata", "%(genre,genres|)l:(?P<genre>.*)",
            "--parse-metadata", "%(release_date>%Y-%m-%d,upload_date>%Y-%m-%d|)s:(?P<meta_date>.*)",
            // Share or private-token URLs belong in the queue, not inside the media file.
            "--parse-metadata", "%(webpage_url|)s:(?P<meta_comment>)(?P<meta_purl>).*",
            // Use only relative filenames. The runner sets the working directory to the staging folder.
            "--output", "%(track,title,id).130B [%(id)s].%(ext)s",
            "--windows-filenames",
            "--output-na-placeholder", "null",
            "--progress", "--newline", "--no-colors",
            "--progress-template", "download:@flacora-ytdlp-progress %(progress._percent_str)s",
            "--print", r#"before_dl:@flacora {"event":"track","title":%(track,title)j,"artist":%(flacora_artist)j,"album":%(album)j,"cover":%(thumbnail)j}"#,
            "--print", r#"post_process:@flacora {"event":"stage","text":"Tagging Audio"}"#,
            "--print", r#"after_move:@flacora {"event":"quality","text":%(ext)j}"#,
            "--print", r#"after_move:@flacora {"event":"saved","path":%(filepath)j}"#,
            "--", url,
        ].into_iter().map(str::to_owned).collect()
    }
}

pub fn progress(line: &str) -> Option<f32> {
    let percent = line.strip_prefix("@flacora-ytdlp-progress ")?.trim().strip_suffix('%')?.parse::<f32>().ok()?;
    percent.is_finite().then(|| (percent / 100.0).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soundcloud_uses_only_its_extractor_and_embeds_tags_without_forcing_flac() {
        let url = "https://soundcloud.com/artist/song";
        let args = Provider::SoundCloud.args(url);
        assert!(args.windows(2).any(|pair| pair == ["--use-extractors", "soundcloud"]));
        assert!(args.windows(2).any(|pair| pair == ["--audio-format", "best"]));
        assert!(!args.iter().any(|arg| matches!(arg.as_str(), "--paths" | "--ffmpeg-location")),
            "the working directory and PATH are set by the runner, not interpreted by yt-dlp");
        assert!(args.iter().any(|arg| arg == "--embed-metadata"));
        assert!(args.iter().any(|arg| arg == "--embed-thumbnail"));
        assert_eq!(&args[args.len() - 2..], &["--", url]);
    }

    #[test]
    fn only_track_and_share_paths_match() {
        let provider = Provider::SoundCloud;
        assert_eq!(provider.link("soundcloud.com", "/artist/song/"), Some(Link::Track));
        assert_eq!(provider.link("on.soundcloud.com", "/code"), Some(Link::Share));
        assert_eq!(provider.link("soundcloud.com", "/artist/sets/album"), None);
        assert_eq!(provider.link("soundcloud.com.example.com", "/artist/song"), None);
    }
}
