import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

SOURCES = (
    '.titania/production-proof.lock', '.moon/tasks/all.yml',
    '.titania/profiles/strict-ai/policy.toml', '.titania/profiles/strict-ai/exceptions.toml',
    'Cargo.toml', 'Cargo.lock', '.cargo/config.toml', 'rust-toolchain.toml',
    'contracts/proof_obligations.yaml', 'crates/titania-core/Cargo.toml',
    'crates/titania-core/src/lib.rs', 'crates/titania-core/src/receipt.rs',
    'crates/titania-core/src/receipt/schema.rs', 'crates/titania-core/src/receipt/serde_support.rs',
)
TOOLCHAIN = '1.95.0-x86_64-unknown-linux-gnu'
DRIFT = 'workspace or verifier inputs changed during the attempt'


def read_json(path):
    return json.loads(path.read_bytes())


def write_json(path, value):
    path.write_text(json.dumps(value))


def script(path, program):
    path.write_text(f'#!{sys.executable}\n{program}')
    path.chmod(0o700)


def observe_rustup():
    bin_dir = Path(sys.argv[0]).resolve().parent
    state = read_json(bin_dir / 'case.json')
    argv = sys.argv[1:]
    parent = Path(os.readlink(f'/proc/{os.getppid()}/exe'))
    event = {'argv': argv, 'parent': str(parent)}
    trace = bin_dir / 'trace.jsonl'
    marker = bin_dir / 'native-started'
    if parent.name == 'verus' and not marker.is_file():
        changed = state['change']
        if changed in ('policy', 'payload'):
            target = Path(state['target'])
            target.write_bytes(target.read_bytes() + b'\n')
            event['changed'] = str(target)
        marker.touch()
    if state['change'] == 'rust' and marker.is_file() and parent.name == 'titania-check':
        if argv == ['which', '--toolchain', TOOLCHAIN, 'rustc']:
            event['changed'] = 'post-run Rust sysroot identity'
            with trace.open('a') as output:
                output.write(json.dumps(event) + '\n')
            print(bin_dir / 'after-rustc')
            return
    with trace.open('a') as output:
        output.write(json.dumps(event) + '\n')
    rustup = state['rustup']
    os.execv(rustup, [rustup, *argv])


def copy_inputs(repo, root):
    for name in SOURCES:
        target = root / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(repo / name, target)
    shutil.copytree(repo / 'verification/verus', root / 'verification/verus')


def run_attempt(cli, root, env, name, dest, expected):
    out = root / '.titania/out/production-proof'
    before = set(out.glob('attempt-*'))
    command = [str(cli), 'verify-production-proofs']
    result = subprocess.run(command, cwd=root, env=env, capture_output=True, timeout=35)
    [attempt] = set(out.glob('attempt-*')) - before
    captured = dest / name
    shutil.copytree(attempt, captured)
    (captured / 'cli.stdout').write_bytes(result.stdout)
    (captured / 'cli.stderr').write_bytes(result.stderr)
    trace = Path(env['CARGO_HOME']) / 'bin/trace.jsonl'
    shutil.copy2(trace, captured / 'rustup.trace.jsonl')
    write_json(captured / 'command.json', {'argv': command, 'cwd': str(root), 'exit_status': result.returncode})
    write_json(captured / 'attempt-name.json', attempt.name)
    assert read_json(attempt / 'status.json') == dict(code=0, signal=None, timed_out=False, output_limit=False)
    native = read_json(attempt / 'verus.stdout')['verification-results']
    assert native['success'] and native['is-verifying-entire-crate'] and native['verified'] == 3 and native['errors'] == 0
    decision = read_json(attempt / 'verdict.json')
    if expected is None:
        assert result.returncode == 0 and decision['verdict'] == 'pass' and decision['verified'] == 3
        assert decision['inputs_sha256'] == hashlib.sha256((attempt / 'inputs.json').read_bytes()).hexdigest()
    else:
        assert result.returncode == 1 and decision == dict(verdict='deny', reason=expected), decision
        assert ('Production proof denied: ' + expected).encode() in result.stderr
    print(f'{name}: CLI={result.returncode}, native={native["verified"]} verified, verdict={decision}', flush=True)
    return attempt


def witness(repo, cli, source_tool, rustup, work, dest):
    root = work / 'workspace'
    root.mkdir()
    copy_inputs(repo, root)
    tool = work / 'verus'
    shutil.copytree(source_tool, tool)
    rustc = subprocess.check_output([rustup, 'which', '--toolchain', TOOLCHAIN, 'rustc'], text=True).strip()
    bin_dir = work / 'cargo/bin'
    bin_dir.mkdir(parents=True)
    alternate = work / 'alternate-sysroot'
    alternate.mkdir()
    driver = str(Path(__file__).resolve())
    script(bin_dir / 'rustup', f'import runpy; runpy.run_path({driver!r})["observe_rustup"]()\n')
    script(bin_dir / 'after-rustc', f'import os,sys\nif sys.argv[1:] == ["--print", "sysroot"]: print({str(alternate)!r})\nelse: os.execv({rustc!r}, [{rustc!r}, *sys.argv[1:]])\n')
    env = dict(os.environ, CARGO_HOME=str(bin_dir.parent), TITANIA_VERUS_ROOT=str(tool))
    state_file = bin_dir / 'case.json'
    trace = bin_dir / 'trace.jsonl'
    marker = bin_dir / 'native-started'
    state = {'rustup': rustup}
    write_json(state_file, dict(state, change='none'))
    first = run_attempt(cli, root, env, 'initial-authentic-pass', dest, None)
    original = (first / 'verdict.json').read_bytes()
    for name, target, reason in (
        ('policy', root / SOURCES[2], DRIFT),
        ('payload', tool / 'version.json', 'production proof digest pin mismatch: version.json'),
        ('rust', None, DRIFT),
    ):
        marker.unlink(missing_ok=True)
        trace.unlink(missing_ok=True)
        data = target.read_bytes() if target else None
        write_json(state_file, dict(state, change=name, target=str(target)))
        run_attempt(cli, root, env, f'late-{name}-drift', dest, reason)
        events = [json.loads(line) for line in trace.read_text().splitlines()]
        assert marker.is_file() and sum('changed' in event for event in events) == 1
        if target:
            assert target.read_bytes() != data
            target.write_bytes(data)
        assert (first / 'verdict.json').read_bytes() == original
    write_json(state_file, dict(state, change='none'))
    final = run_attempt(cli, root, env, 'fresh-pass-after-restoring-inputs', dest, None)
    assert first != final and (final / 'verdict.json').read_bytes() != original


def main():
    repo, cli, source_tool = (Path(arg).resolve(strict=True) for arg in sys.argv[1:4])
    rustup = str(Path(sys.argv[4]).resolve(strict=True))
    evidence = (repo / '.beads/tn-bd7y/evidence').resolve(strict=True)
    dest = Path(tempfile.mkdtemp(prefix='late-drift-', dir=evidence))
    print(dest, flush=True)
    with tempfile.TemporaryDirectory(prefix='tn-bd7y-late-drift-', dir='/tmp') as dirname:
        witness(repo, cli, source_tool, rustup, Path(dirname), dest)


if __name__ == '__main__':
    main()
