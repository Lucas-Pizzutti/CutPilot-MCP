<#
.SYNOPSIS
    Compila o servidor Rust (kdenlive-mcp.exe), executa testes e sincroniza o plugin instalado do Antigravity.
.DESCRIPTION
    1. Localiza cargo.exe (PATH ou %USERPROFILE%\.cargo\bin).
    2. Valida consistência ESTRITA de versão entre server-rs/Cargo.toml e plugin.json (falha em caso de divergência).
    3. Executa `cargo test` (salvo -SkipTests) e `cargo build --release`.
    4. Atualiza `bin/kdenlive-mcp.exe` no repositório e limpa backups `.old` desbloqueados.
    5. Espelha `bin/`, `assets/`, `skills/`, `plugin.json`, `README.md` e `LICENSE` para o plugin instalado
       (removendo arquivos obsoletos deletados do repo), preservando o `mcp_config.json` local do plugin.
#>
[CmdletBinding()]
param(
    [switch]$SkipTests,
    [switch]$NoSync,
    [string]$PluginDir = (Join-Path $env:USERPROFILE ".gemini\config\plugins\kdenlive")
)

$ErrorActionPreference = "Stop"

# Recarrega PATH do registro (User + Machine) para localizar cargo/dlltool mesmo em shells antigos.
$regUserPath = [Environment]::GetEnvironmentVariable("Path", "User")
$regSysPath = [Environment]::GetEnvironmentVariable("Path", "Machine")
if ($regUserPath -or $regSysPath) {
    $env:PATH = "$regUserPath;$regSysPath;$env:PATH"
}

$RepoRoot = Split-Path -Parent $PSScriptRoot
$ServerDir = Join-Path $RepoRoot "server-rs"
$RepoBinDir = Join-Path $RepoRoot "bin"
$RepoExe = Join-Path $RepoBinDir "kdenlive-mcp.exe"
$CargoToml = Join-Path $ServerDir "Cargo.toml"
$PluginJson = Join-Path $RepoRoot "plugin.json"

function Resolve-Cargo {
    $cmd = Get-Command cargo -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $defaultCargo = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
    if (Test-Path $defaultCargo) { return $defaultCargo }
    throw "cargo.exe não encontrado no PATH nem em '$defaultCargo'. Instale o Rust com: winget install Rustlang.Rustup"
}

function Clear-OldBackups {
    param([Parameter(Mandatory)][string]$Directory)
    if (-not (Test-Path $Directory)) { return }
    Get-ChildItem -Path $Directory -Filter "*.old" -File -ErrorAction SilentlyContinue | ForEach-Object {
        try {
            Remove-Item -Path $_.FullName -Force -ErrorAction Stop
            Write-Host "    Limpo backup antigo: $($_.Name)" -ForegroundColor DarkGray
        } catch {
            # Ainda bloqueado por processo em execução; será limpo na próxima sincronização.
        }
    }
}

function Copy-ExeSafe {
    param(
        [Parameter(Mandatory)][string]$Source,
        [Parameter(Mandatory)][string]$Destination
    )
    $destDir = Split-Path -Parent $Destination
    if (-not (Test-Path $destDir)) {
        New-Item -ItemType Directory -Path $destDir -Force | Out-Null
    }
    Clear-OldBackups -Directory $destDir

    try {
        Copy-Item -Path $Source -Destination $Destination -Force -ErrorAction Stop
        return $false
    } catch {
        # Windows permite renomear um .exe em execução no mesmo volume para liberar o caminho final.
        if (Test-Path $Destination) {
            $oldBackup = "$Destination.old"
            if (Test-Path $oldBackup) {
                $stamp = Get-Date -Format "yyyyMMddHHmmss"
                $oldBackup = "$Destination.$stamp.old"
            }
            Move-Item -Path $Destination -Destination $oldBackup -Force -ErrorAction Stop
            Copy-Item -Path $Source -Destination $Destination -Force -ErrorAction Stop
            return $true
        }
        throw
    }
}

function Sync-MirrorDirectory {
    param(
        [Parameter(Mandatory)][string]$Source,
        [Parameter(Mandatory)][string]$Destination
    )
    if (-not (Test-Path $Source)) { return }
    if (-not (Test-Path $Destination)) {
        New-Item -ItemType Directory -Path $Destination -Force | Out-Null
    }

    $srcRoot = (Resolve-Path $Source).Path.TrimEnd('\', '/')
    $dstRoot = (Resolve-Path $Destination).Path.TrimEnd('\', '/')

    # 1. Cria subdiretórios e copia todos os arquivos atuais do repositório
    Get-ChildItem -Path $srcRoot -Recurse -Directory | ForEach-Object {
        $rel = $_.FullName.Substring($srcRoot.Length).TrimStart('\', '/')
        $targetSub = Join-Path $dstRoot $rel
        if (-not (Test-Path $targetSub)) {
            New-Item -ItemType Directory -Path $targetSub -Force | Out-Null
        }
    }
    Get-ChildItem -Path $srcRoot -Recurse -File | ForEach-Object {
        $rel = $_.FullName.Substring($srcRoot.Length).TrimStart('\', '/')
        $targetFile = Join-Path $dstRoot $rel
        $targetParent = Split-Path -Parent $targetFile
        if (-not (Test-Path $targetParent)) {
            New-Item -ItemType Directory -Path $targetParent -Force | Out-Null
        }
        Copy-Item -Path $_.FullName -Destination $targetFile -Force
    }

    # 2. Remove arquivos obsoletos no destino que não existem mais na origem
    Get-ChildItem -Path $dstRoot -Recurse -File | ForEach-Object {
        $rel = $_.FullName.Substring($dstRoot.Length).TrimStart('\', '/')
        $srcCand = Join-Path $srcRoot $rel
        if (-not (Test-Path $srcCand)) {
            Remove-Item -Path $_.FullName -Force
            Write-Host "    Removido obsoleto: $rel" -ForegroundColor DarkGray
        }
    }

    # 3. Remove diretórios obsoletos no destino (dos mais profundos para os mais rasos)
    Get-ChildItem -Path $dstRoot -Recurse -Directory |
        Sort-Object { $_.FullName.Length } -Descending |
        ForEach-Object {
            $rel = $_.FullName.Substring($dstRoot.Length).TrimStart('\', '/')
            $srcCand = Join-Path $srcRoot $rel
            if (-not (Test-Path $srcCand)) {
                Remove-Item -Path $_.FullName -Recurse -Force
                Write-Host "    Removida pasta obsoleta: $rel" -ForegroundColor DarkGray
            }
        }
}

Write-Host "==> Verificando versões..." -ForegroundColor Cyan
$cargoMatch = Select-String -Path $CargoToml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
$cargoVersion = if ($cargoMatch) { $cargoMatch.Matches.Groups[1].Value } else { "" }
$pluginMeta = Get-Content $PluginJson -Raw | ConvertFrom-Json
$pluginVersion = "$($pluginMeta.version)"

if (-not $cargoVersion -or -not $pluginVersion) {
    throw "Não foi possível extrair a versão de Cargo.toml ('$cargoVersion') ou plugin.json ('$pluginVersion')."
}
if ($cargoVersion -ne $pluginVersion) {
    throw "Versão divergente detectada: server-rs/Cargo.toml=$cargoVersion vs plugin.json=$pluginVersion. Sincronize as versões antes de compilar."
}
Write-Host "    Versão sincronizada: v$cargoVersion" -ForegroundColor Green

$cargoExe = Resolve-Cargo
Write-Host "==> Usando Cargo: $cargoExe" -ForegroundColor Cyan

Push-Location $ServerDir
try {
    if (-not $SkipTests) {
        Write-Host "==> Executando cargo test..." -ForegroundColor Cyan
        & $cargoExe test
        if ($LASTEXITCODE -ne 0) { throw "cargo test falhou (exit $LASTEXITCODE)." }
    }

    Write-Host "==> Compilando release (kdenlive-mcp.exe)..." -ForegroundColor Cyan
    & $cargoExe build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release falhou (exit $LASTEXITCODE)." }
} finally {
    Pop-Location
}

$BuiltExe = Join-Path $ServerDir "target\release\kdenlive-mcp.exe"
if (-not (Test-Path $BuiltExe)) {
    throw "Binário esperado não encontrado em: $BuiltExe"
}

Write-Host "==> Atualizando binário do repositório: $RepoExe" -ForegroundColor Cyan
$repoLocked = Copy-ExeSafe -Source $BuiltExe -Destination $RepoExe
if ($repoLocked) {
    Write-Warning "O binário do repositório estava em uso; versão anterior movida para .old."
}

if (-not $NoSync) {
    if (-not (Test-Path $PluginDir)) {
        Write-Warning "Pasta do plugin instalado não encontrada em '$PluginDir'. Pulando sync."
    } else {
        Write-Host "==> Sincronizando plugin instalado em: $PluginDir" -ForegroundColor Cyan
        $pluginExe = Join-Path $PluginDir "bin\kdenlive-mcp.exe"
        $pluginLocked = Copy-ExeSafe -Source $BuiltExe -Destination $pluginExe

        foreach ($file in @("plugin.json", "README.md", "LICENSE")) {
            $srcFile = Join-Path $RepoRoot $file
            if (Test-Path $srcFile) {
                Copy-Item -Path $srcFile -Destination (Join-Path $PluginDir $file) -Force
            }
        }
        foreach ($folder in @("assets", "skills")) {
            $srcFolder = Join-Path $RepoRoot $folder
            $dstFolder = Join-Path $PluginDir $folder
            Sync-MirrorDirectory -Source $srcFolder -Destination $dstFolder
        }

        Write-Host "    mcp_config.json local preservado." -ForegroundColor DarkGray
        if ($pluginLocked) {
            Write-Warning "kdenlive-mcp.exe do plugin estava em execução (antigo movido para .old). Reinicie/recarregue o Antigravity para ativar a v$cargoVersion."
        } else {
            Write-Host "==> Plugin sincronizado com sucesso para v$cargoVersion!" -ForegroundColor Green
        }
    }
}

$sizeKB = [Math]::Round((Get-Item $RepoExe).Length / 1KB, 1)
Write-Host "==> Concluído! kdenlive-mcp.exe v$cargoVersion ($sizeKB KB)" -ForegroundColor Green
