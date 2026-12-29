const vscode = require("vscode");
const { LanguageClient, TransportKind } = require("vscode-languageclient/node");

let client;

function activate(context) {
  const config = vscode.workspace.getConfiguration("eris");
  const command = config.get("serverPath", "eris");
  const args = config.get("serverArgs", ["lsp"]);

  const serverOptions = {
    command,
    args,
    transport: TransportKind.stdio,
  };

  const clientOptions = {
    documentSelector: [{ scheme: "file", language: "erisscript" }],
    synchronize: {
      fileEvents: vscode.workspace.createFileSystemWatcher("**/*.ers"),
    },
  };

  client = new LanguageClient(
    "eris-lsp",
    "ErisScript Language Server",
    serverOptions,
    clientOptions
  );

  client.start().catch((err) => {
    vscode.window.showErrorMessage(
      `Failed to start ErisScript LSP ('${command} ${args.join(" ")}'). ` +
        `Ensure 'eris' is installed on PATH or configure 'eris.serverPath'. (${err.message || err})`
    );
  });

  context.subscriptions.push(client);
}

function deactivate() {
  if (!client) {
    return undefined;
  }
  return client.stop();
}

module.exports = { activate, deactivate };
