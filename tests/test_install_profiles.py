"""#124: install.sh must never delete saved browser profiles.

The Rust daemon keeps saved browser profiles in
$XDG_DATA_HOME/hypr-computer/profiles, by default
~/.local/share/hypr-computer/profiles: inside the folder the Python install
lives in. install.sh's download fallback (no git checkout) moves that folder
to <dir>.prev and deletes it after the self-check, logins and all.

Each test installs releases built from this checkout into a throwaway HOME,
served from a throwaway repo as file:// URLs, with the fakes in
tests/install/fakes first on PATH (no Hyprland, no uv, no agent CLI, no sudo
is reached). Interface: tests/install/README.md, "Layer 1".
"""
import hashlib
import os
import shutil
import stat
import subprocess
import tempfile

import pytest

SRC = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
FAKES = os.path.join(SRC, "tests", "install", "fakes")
FORBIDDEN = ["sudo", "pacman", "claude", "codex", "gemini", "opencode", "cursor-agent", "mise"]

# The test guard (tests/guard) lets a test run only Python, uv and programs in temporary folders. These tests
# run git, tar and bash on throwaway files, with the desktop's programs faked first on PATH, so each is started
# through this trampoline in a temporary folder.
TRAMPOLINE = os.path.join(tempfile.mkdtemp(prefix="hc-install-"), "run")
with open(TRAMPOLINE, "w") as _f:
    _f.write('#!/bin/sh\nexec "$@"\n')
os.chmod(TRAMPOLINE, 0o755)


def sh(*args, cwd=None, env=None):
    return subprocess.run([TRAMPOLINE, *args], cwd=cwd, env=env, check=True, capture_output=True,
                          text=True).stdout


def git(cwd, *args):
    return sh("git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "advice.detachedHead=false",
              *args, cwd=cwd)


@pytest.fixture(scope="module")
def releases(tmp_path_factory):
    """A bare repo whose tags are releases of this checkout, each also served as the tarball GitHub
    would serve (<repo>/archive/refs/tags/<tag>.tar.gz). Returns its file:// URL."""
    base = tmp_path_factory.mktemp("releases")
    work, bare = base / "work", base / "repo.git"
    files = sh("git", "-C", SRC, "ls-files", "-z").split("\0")
    for f in filter(None, files):
        src = os.path.join(SRC, f)
        if not os.path.lexists(src):
            continue
        dst = work / f
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dst, follow_symlinks=False)
    git(base, "init", "-q", "--bare", str(bare))
    git(work, "init", "-q", "-b", "main")
    try:
        old_installer = sh("git", "-C", SRC, "show", "v0.8.0:install.sh")
    except subprocess.CalledProcessError:
        pytest.fail("this test needs the tag v0.8.0 in the checkout (git fetch --tags; in CI, fetch-depth: 0)")
    plugin = work / ".claude-plugin" / "plugin.json"
    text = plugin.read_text()
    current = text.split('"version"', 1)[1].split('"')[1]

    def release(version, tag=None, installer=None):
        plugin.write_text(text.replace(f'"version": "{current}"', f'"version": "{version}"', 1))
        fixed = open(os.path.join(SRC, "install.sh")).read()
        (work / "install.sh").write_text(installer if installer is not None else fixed)
        tag = tag or f"v{version}"
        git(work, "add", "-A")
        git(work, "commit", "-qm", tag, "--allow-empty")
        git(work, "tag", tag)
        git(work, "push", "-q", str(bare), "HEAD:refs/heads/main", tag)
        out = bare / "archive" / "refs" / "tags"
        out.mkdir(parents=True, exist_ok=True)
        git(work, "archive", "--format=tar.gz", f"--prefix=hypr-computer-{tag.lstrip('v')}/",
            "-o", str(out / f"{tag}.tar.gz"), tag)

    release("9.7.0", installer=old_installer)  # what v0.8.0 users run: the unfixed installer
    release("9.8.0")
    release("9.9.0")
    release("9.9.1", tag="v9.9.9")  # a tag whose plugin.json says another version
    return f"file://{bare}"


class World:
    def __init__(self, tmp, repo):
        self.tmp = tmp
        self.repo = repo
        self.home = tmp / "home"
        self.state = tmp / "state"
        fakebin = tmp / "fakebin"
        for d in (self.home, self.state, fakebin, tmp / "run"):
            d.mkdir()
        (self.home / ".local" / "bin").mkdir(parents=True)
        for name in ("hyprctl", "uv"):
            shutil.copy(os.path.join(FAKES, name), fakebin / name)
        for name in FORBIDDEN:
            shutil.copy(os.path.join(FAKES, "forbidden"), fakebin / name)
        self.env = {
            "PATH": f"{fakebin}:{self.home / '.local' / 'bin'}:{os.environ['PATH']}",
            "HOME": str(self.home),
            "XDG_RUNTIME_DIR": str(tmp / "run"),
            "HC_FAKE_STATE": str(self.state),
            "HYPR_COMPUTER_REPO": repo,
            "LANG": "C.UTF-8",
        }
        self.dir = self.home / ".local" / "share" / "hypr-computer"

    def tarball_install(self, tag):
        """The install as the download fallback leaves it: the release's tarball unpacked, no .git."""
        self.dir.mkdir(parents=True)
        tarball = self.repo.removeprefix("file://") + f"/archive/refs/tags/{tag}.tar.gz"
        sh("tar", "xzf", tarball, "-C", str(self.dir), "--strip-components", "1")
        os.symlink(self.dir / "bin" / "hypr-computer", self.home / ".local" / "bin" / "hypr-computer")

    def git_install(self, tag):
        self.dir.parent.mkdir(parents=True)
        git(self.tmp, "clone", "-q", "--depth", "1", "--branch", tag, self.repo, str(self.dir))
        os.symlink(self.dir / "bin" / "hypr-computer", self.home / ".local" / "bin" / "hypr-computer")

    def update(self, *args):
        """`hypr-computer update`, as the user runs it."""
        return subprocess.run([TRAMPOLINE, "bash", str(self.dir / "bin" / "hypr-computer"), "update", "--no-system",
                               *args],
                              env=self.env, cwd=self.home, capture_output=True, text=True, timeout=300,
                              stdin=subprocess.DEVNULL)

    def version(self):
        plugin = (self.dir / ".claude-plugin" / "plugin.json").read_text()
        return plugin.split('"version"', 1)[1].split('"')[1]

    def fail_self_check(self):
        (self.state / "uv-check-exit").write_text("1")

    @property
    def profiles(self):
        return self.dir / "profiles"

    def make_profiles(self):
        """Two saved profiles, as Chromium leaves them: private dirs, private files, and the dangling
        SingletonLock symlink."""
        for name, cookie in (("work", b"\x00work-login\xff" * 50), ("bank", os.urandom(4096))):
            default = self.profiles / name / "Default"
            default.mkdir(parents=True)
            (default / "Cookies").write_bytes(cookie)
            (default / "Preferences").write_text('{"profile": {"name": "%s"}}' % name)
            os.symlink(f"myhost-{len(name)}234", self.profiles / name / "SingletonLock")
            for f in (default / "Cookies", default / "Preferences"):
                os.chmod(f, 0o600)
            for d in (default, self.profiles / name):
                os.chmod(d, 0o700)
        os.chmod(self.profiles, 0o700)
        return snapshot(self.profiles)

    def leftover_logins(self):
        """Copies of a profile's cookies outside the install, in the fallback's side dirs."""
        found = []
        for side in (".prev", ".new", ".failed"):
            for root, _dirs, files in os.walk(f"{self.dir}{side}"):
                found += [os.path.join(root, f) for f in files if f == "Cookies"]
        return found


def snapshot(top):
    """Every entry under top: its kind, mode, and bytes (hashed) or link target."""
    snap = {}
    for root, dirs, files in os.walk(top):
        for name in dirs + files:
            path = os.path.join(root, name)
            st = os.lstat(path)
            rel = os.path.relpath(path, top)
            if stat.S_ISLNK(st.st_mode):
                snap[rel] = ("link", os.readlink(path))
            elif stat.S_ISDIR(st.st_mode):
                snap[rel] = ("dir", oct(stat.S_IMODE(st.st_mode)))
            else:
                snap[rel] = ("file", oct(stat.S_IMODE(st.st_mode)),
                             hashlib.sha256(open(path, "rb").read()).hexdigest())
    snap["."] = ("dir", oct(stat.S_IMODE(os.lstat(top).st_mode)))
    return snap


@pytest.fixture
def world(tmp_path, releases):
    return World(tmp_path, releases)


def said(run):
    return f"exit {run.returncode}\nstdout:\n{run.stdout}\nstderr:\n{run.stderr}"


def test_an_update_by_the_download_fallback_keeps_the_profiles(world):
    world.tarball_install("v9.8.0")
    before = world.make_profiles()

    run = world.update("--ref=v9.9.0")

    assert run.returncode == 0, said(run)
    assert world.version() == "9.9.0", said(run)
    assert world.profiles.is_dir(), f"the update deleted the saved profiles (#124)\n{said(run)}"
    assert snapshot(world.profiles) == before, "the update changed the saved profiles"
    assert world.leftover_logins() == [], "a copy of the profiles was left beside the install"


def test_an_update_started_by_the_v0_8_0_installer_keeps_the_profiles(world):
    # Users on v0.8.0 run its unfixed installer: it moves the install, profiles and all, to <dir>.prev,
    # then hands over to the new release's install.sh, which deletes <dir>.prev once the self-check passes.
    world.tarball_install("v9.7.0")
    before = world.make_profiles()

    run = world.update("--ref=v9.9.0")

    assert run.returncode == 0, said(run)
    assert world.version() == "9.9.0", said(run)
    assert world.profiles.is_dir(), f"the update deleted the saved profiles (#124)\n{said(run)}"
    assert snapshot(world.profiles) == before, "the update changed the saved profiles"
    assert world.leftover_logins() == [], "a copy of the profiles was left beside the install"


def test_a_fallback_update_that_fails_its_self_check_keeps_the_profiles(world):
    world.tarball_install("v9.8.0")
    before = world.make_profiles()
    world.fail_self_check()

    run = world.update("--ref=v9.9.0")

    assert run.returncode != 0, said(run)
    assert world.version() == "9.8.0", f"the previous version must be restored\n{said(run)}"
    assert world.profiles.is_dir(), f"the rollback lost the saved profiles\n{said(run)}"
    assert snapshot(world.profiles) == before, "the rollback changed the saved profiles"
    assert world.leftover_logins() == [], "a copy of the profiles was left beside the install"


def test_a_fallback_update_to_a_mismatched_tag_keeps_the_profiles(world):
    world.tarball_install("v9.8.0")
    before = world.make_profiles()

    run = world.update("--ref=v9.9.9")

    assert run.returncode != 0 and "is broken" in run.stderr + run.stdout, said(run)
    assert world.version() == "9.8.0", said(run)
    assert snapshot(world.profiles) == before, "refusing the release changed the saved profiles"
    assert world.leftover_logins() == [], "a copy of the profiles was left beside the install"


def test_a_git_update_keeps_the_profiles(world):
    world.git_install("v9.8.0")
    before = world.make_profiles()

    run = world.update("--ref=v9.9.0")

    assert run.returncode == 0, said(run)
    assert world.version() == "9.9.0", said(run)
    assert snapshot(world.profiles) == before, "the update changed the saved profiles"
