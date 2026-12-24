#!/bin/sh
# Brings the history of bloody/pkg into the local Allianaab2m/kekkijyutsu repository.
#
# `git subtree split` turns the commits that touched bloody/pkg into a branch whose root is that
# folder; kekkijyutsu merges it. The split is deterministic, so running this again only adds the
# new commits. kekkijyutsu's own root files (README.md, workspace.blood) are kept, and the
# workspace's member list is rewritten from the folders that hold a package.blood.
# Nothing is pushed anywhere.
set -eu

repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
target=${KEKKIJYUTSU:-$HOME/ghq/github.com/Allianaab2m/kekkijyutsu}
branch=kekkijyutsu-split

[ -d "$target/.git" ] || { echo "no repository at $target (ghq create Allianaab2m/kekkijyutsu)" >&2; exit 1; }

git -C "$repo" branch -f "$branch" "$(git -C "$repo" subtree split --prefix=bloody/pkg)" >/dev/null

git -C "$target" pull --no-edit --no-rebase "$repo" "$branch"

members=$(cd "$target" && for d in */; do [ -f "$d/package.blood" ] && printf '"%s", ' "${d%/}"; done | sed 's/, $//')
cat > "$target/workspace.blood" <<EOF
/// Blood packages, one folder per package.
Workspace {
    members: [$members]
    toolchain: "0.0.21"
}
EOF
(cd "$target" && PATH="$HOME/.blood/bin:$PATH" blood pkg lock >/dev/null)
git -C "$target" add workspace.blood
[ -f "$target/package.lock" ] && git -C "$target" add package.lock
if ! git -C "$target" diff --cached --quiet; then
    git -C "$target" commit -q -m "chore: workspace のメンバーと依存のロックを更新する"
fi
git -C "$target" log --oneline -1
