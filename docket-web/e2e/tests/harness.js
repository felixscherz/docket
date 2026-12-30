// A throwaway docket for one test: its own HOME, config and state, dk serve with the fake agent as the
// harness `fake`, a project with a workspace `w`, and dk-web on a free port.
const { spawn, execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const readline = require('node:readline');

const TARGET = path.resolve(__dirname, '../../../target/debug');
const DK = path.join(TARGET, 'dk');
const DK_WEB = path.join(TARGET, 'dk-web');

function sleep(ms) { return new Promise((r) => setTimeout(r, ms)); }

class Docket {
  // `installed` runs copies of dk and dk-web outside Cargo's target folder, which have an installed docket's defaults.
  constructor({ installed = false } = {}) {
    [this.dkBin, this.webBin] = [DK, DK_WEB];
    this.root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'dk-e2e-')));
    for (const d of ['home', 'config', 'state', 'bin', 'proj']) fs.mkdirSync(path.join(this.root, d));
    if (installed) {
      const copy = (from) => {
        const to = path.join(this.root, 'bin', path.basename(from));
        fs.copyFileSync(from, to);
        execFileSync(to, ['--version'], { stdio: 'ignore' });
        return to;
      };
      [this.dkBin, this.webBin] = [copy(DK), copy(DK_WEB)];
    }
    const launcher = path.join(this.root, 'bin/fake-launcher');
    fs.writeFileSync(launcher, `#!/bin/sh\nexec "${DK}" __fake-agent\n`, { mode: 0o755 });
    fs.writeFileSync(path.join(this.root, 'config/config.toml'),
      `bots = []\nprojects = []\nharness = "fake"\n[launchers]\nfake = { acp = ["${launcher}"] }\n`);
    this.env = { ...process.env };
    for (const v of ['DOCKET_DIR', 'DOCKET_KIND', 'DOCKET_NAME', 'DOCKET_PROJECT_DIR', 'DOCKET_HARNESS',
      'DOCKET_SESSION', 'DOCKET_STARTED_BY', 'DOCKET_FOR', 'DOCKET_BOT_ID', 'DOCKET_PORT_OFFSET', 'DOCKET_SOCKET', 'XDG_STATE_HOME', 'XDG_CONFIG_HOME']) {
      delete this.env[v];
    }
    Object.assign(this.env, {
      HOME: path.join(this.root, 'home'),
      DOCKET_CONFIG_DIR: path.join(this.root, 'config'),
      DOCKET_STATE_DIR: path.join(this.root, 'state'),
      DOCKET_TIMEOUT_SCALE: '0.05',
      GIT_AUTHOR_NAME: 't', GIT_AUTHOR_EMAIL: 't@example.com',
      GIT_COMMITTER_NAME: 't', GIT_COMMITTER_EMAIL: 't@example.com',
    });
    this.project = path.join(this.root, 'proj');
  }

  dk(args, cwd = this.project) {
    return execFileSync(this.dkBin, args, { cwd, env: this.env, encoding: 'utf8' }).trim();
  }

  git(args, cwd) {
    execFileSync('git', args, { cwd, env: this.env, stdio: 'ignore' });
  }

  async startServe() {
    this.serve = spawn(this.dkBin, ['serve'], { cwd: this.root, env: this.env, stdio: 'ignore' });
    const sock = path.join(this.root, 'state/dk.sock');
    for (let i = 0; i < 200; i++) {
      try {
        execFileSync(this.dkBin, ['ws', 'ls'], { cwd: this.root, env: this.env, stdio: 'ignore' });
        return;
      } catch { await sleep(50); }
    }
    throw new Error(`dk serve did not start (${sock})`);
  }

  killServe() {
    if (this.serve) { this.serve.kill('SIGKILL'); this.serve = null; }
  }

  // A project `proj` with a repository `api` and a workspace `w`.
  setUpWorkspace() {
    const src = path.join(this.root, 'src-api');
    fs.mkdirSync(src);
    this.git(['init', '-q', '-b', 'main'], src);
    fs.writeFileSync(path.join(src, 'README.md'), '# api\n');
    this.git(['add', '.'], src);
    this.git(['commit', '-q', '-m', 'init'], src);
    const bare = path.join(this.root, 'remotes/api.git');
    fs.mkdirSync(path.dirname(bare));
    this.git(['clone', '-q', '--bare', src, bare], this.root);
    this.dk(['init']);
    this.dk(['repo', 'add', `file://${bare}`]);
    this.dk(['ws', 'new', 'w', '--repo', 'api']);
  }

  async startWeb() {
    this.web = spawn(this.webBin, ['--port', '0'], { cwd: this.root, env: this.env, stdio: ['ignore', 'pipe', 'ignore'] });
    const rl = readline.createInterface({ input: this.web.stdout });
    const line = await new Promise((resolve, reject) => {
      rl.once('line', resolve);
      this.web.once('exit', (c) => reject(new Error(`dk-web exited with ${c}`)));
    });
    this.url = line.replace(/^dk-web on /, '');
    return this.url;
  }

  stop() {
    this.killServe();
    if (this.web) this.web.kill('SIGKILL');
    fs.rmSync(this.root, { recursive: true, force: true });
  }
}

module.exports = { Docket };
