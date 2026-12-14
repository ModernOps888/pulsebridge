import * as vscode from 'vscode'
import * as fs from 'fs'
import * as os from 'os'
import * as path from 'path'

function getBridgeUrl(): string {
  const configured = vscode.workspace.getConfiguration('pulsebridge').get<string>('serverUrl')
  if (configured && configured.trim()) {
    return configured.trim().replace(/\/+$/, '')
  }
  return (process.env.PULSEBRIDGE_URL || 'http://127.0.0.1:8080').replace(/\/+$/, '')
}

function getAuthHeaders(): Record<string, string> {
  const headers: Record<string, string> = { 'Content-Type': 'application/json' }
  try {
    const tokenFile = path.join(os.tmpdir(), 'pulsebridge_tokens.json')
    if (fs.existsSync(tokenFile)) {
      const parsed = JSON.parse(fs.readFileSync(tokenFile, 'utf8'))
      if (Array.isArray(parsed) && parsed.length > 0) {
        headers['Authorization'] = `Bearer ${parsed[parsed.length - 1]}`
      }
    }
  } catch (_) {}
  return headers
}

export function activate(context: vscode.ExtensionContext) {
  const statusBar = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Right, 100)
  statusBar.text = '$(device-mobile) PulseBridge'
  statusBar.tooltip = 'Click to open PulseBridge Phone Companion Pairing'
  statusBar.command = 'pulsebridge.openDashboard'
  statusBar.show()
  context.subscriptions.push(statusBar)

  // Track active file save events and report to phone
  const saveListener = vscode.workspace.onDidSaveTextDocument((doc) => {
    const filename = doc.fileName.split(/[\\/]/).pop() || doc.fileName
    reportEvent({
      ide: 'vscode',
      event_type: 'step',
      tool_name: 'file_save',
      tool_action: `Saved file: ${filename}`,
      content: `User or agent modified and saved ${filename}`,
      status: 'DONE',
    })
  })
  context.subscriptions.push(saveListener)

  // Register commands
  const openCmd = vscode.commands.registerCommand('pulsebridge.openDashboard', () => {
    vscode.env.openExternal(vscode.Uri.parse(getBridgeUrl()))
  })
  context.subscriptions.push(openCmd)

  const syncCmd = vscode.commands.registerCommand('pulsebridge.syncNow', () => {
    const workspaceName = vscode.workspace.name || 'Untitled Workspace'
    reportEvent({
      ide: 'vscode',
      event_type: 'status',
      task_title: `Workspace: ${workspaceName}`,
      content: `Active editor: ${vscode.window.activeTextEditor?.document.fileName || 'None'}`,
      percent_complete: 50,
      status: 'waitinginput',
    })
    vscode.window.showInformationMessage('PulseBridge: Workspace state synced to phone companion!')
  })
  context.subscriptions.push(syncCmd)
}

export function deactivate() {}

async function reportEvent(payload: Record<string, unknown>) {
  try {
    await fetch(`${getBridgeUrl()}/api/ingest/event`, {
      method: 'POST',
      headers: getAuthHeaders(),
      body: JSON.stringify(payload),
    })
  } catch (_) {
    // Bridge might not be running yet
  }
}
