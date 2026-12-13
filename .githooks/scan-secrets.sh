#!/usr/bin/env bash
# Blocks commits that contain secrets or personal data.
# Usage: scan-secrets.sh <file-with-text-to-scan>
# Extra private words (names, emails, places, ...) can be listed one per line in
# .git/private-words, which lives inside .git and is never committed. The words of the repository these hooks belong to
# are read too, so a clone that borrows them (core.hooksPath) is scanned for the same words.
set -u
input="$1"
words="$(git rev-parse --git-dir)/private-words:$(cd "$(dirname "$0")/.." && pwd)/.git/private-words"
found=$(WORDS="$words" perl -CS -MEncode -ne '
  BEGIN {
    @pat = (
      ["private key",       qr/-----BEGIN [A-Z ]*PRIVATE KEY-----/],
      ["api key (sk-)",     qr/\bsk-[A-Za-z0-9_-]{20,}/],
      ["xai api key",       qr/\bxai-[A-Za-z0-9]{20,}/],
      ["github token",      qr/\b(gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,})/],
      ["aws key",           qr/\bAKIA[0-9A-Z]{16}\b/],
      ["google api key",    qr/\bAIza[0-9A-Za-z_-]{35}\b/],
      ["api key in url",    qr/[?&](api[-_]?key|token|secret)=[A-Za-z0-9_-]{16,}/i],
      ["ssn-like number",   qr/\b\d{3}-\d{2}-\d{4}\b/],
      ["home path",         qr{/Users/[A-Za-z0-9._-]+|/home/[A-Za-z0-9._-]+}],
      ["email address",     qr/\b[A-Za-z0-9._%+-]+@(?!users\.noreply\.github\.com\b|anthropic\.com\b|example\.(com|org)\b)[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/],
    );
    my %seen;
    for my $file (split /:/, $ENV{WORDS}) {
      next unless open(my $w, "<:encoding(UTF-8)", $file);
      while (my $l = <$w>) { chomp $l; $l =~ s/\r$//; next unless length $l; next if $seen{lc $l}++; push @pat, ["private word", qr/\Q$l\E/i]; }
    }
  }
  $_ = decode("UTF-8", $_);  # a byte that is not UTF-8 becomes U+FFFD; the rest of its line is still read
  $all .= $_;
  for my $p (@pat) { if ($_ =~ $p->[1]) { print "$p->[0] (line $.)\n"; last } }
  END {  # a keypair can span lines: the whole text, without the "+" that starts each line of a diff
    (my $t = $all // "") =~ s/^\+//mg;
    if ($t =~ /\[\s*\d{1,3}(\s*,\s*\d{1,3}){63}\s*\]/) { my $n = () = substr($t, 0, $-[0]) =~ /\n/g; print "solana keypair (line ", $n + 1, ")\n" }
  }
' "$input") || { echo "BLOCKED: the scan did not finish" >&2; exit 1; }
# Where someone is: IP addresses, Windows user folders, coordinates (privacy.py, which says only the kind and line).
found=$(printf '%s\n%s' "$found" "$(python3 -I "$(dirname "$0")/privacy.py" "$input")" | sed '/^$/d')
if [ -n "$found" ]; then
  echo "BLOCKED: possible secret or personal data:" >&2
  echo "$found" | sort -u >&2
  exit 1
fi
exit 0
