# Windows

Touchdown does not run on Windows itself yet. It runs in WSL, the Linux that Windows can install for you. We have not tested WSL by hand, so please [tell us](https://github.com/deepvariance/touchdown/issues) if a step fails.

1. Open PowerShell as administrator, run `wsl --install`, and restart. This installs Ubuntu.
2. Open *Ubuntu* from the Start menu and choose a user name and password.
3. Install the sandbox and git:

   ```sh
   sudo apt update && sudo apt install -y bubblewrap git curl
   ```

4. Install Touchdown:

   ```sh
   curl -fsSL https://github.com/deepvariance/touchdown/releases/latest/download/install.sh | bash
   ```

5. Open a new Ubuntu window and run `touchdown doctor`. It says whether the sandbox works.

Keep your projects inside Linux, for example in `~/code`, not under `/mnt/c`. Files there are much slower, and tools such as npm often have trouble with them. In Windows Explorer you find the Linux files under `\\wsl$`.

If `touchdown doctor` says there is no sandbox, see [Security](security.md).
