# Build para macOS

## Por quê

O nahshot só existia para Windows. Queremos o instalador do macOS publicado no mesmo
release, como o mash-potato já faz (matriz no `release.yml`), e o CI compilando e
testando os dois sistemas para que nada específico de plataforma quebre sem ninguém
ver.

## Objetivos

- `release.yml` em matriz: Windows (NSIS + `.exe`) e macOS universal (Apple silicon e
  Intel: `.dmg` e `.app.tar.gz`). Um job final junta tudo e publica.
- O updater cobre as duas plataformas: `latest.json` com `windows-x86_64` e
  `darwin-aarch64`/`darwin-x86_64` (o mesmo `.app.tar.gz` universal), mais as chaves
  por instalador.
- `ci.yml` roda lint (fmt + clippy) e testes em Windows e macOS.
- O Windows continua exatamente como estava (overlay, hook do Print Screen, toast).

## Fora do escopo

- Assinatura/notarização da Apple (precisa de conta paga). O app do macOS sai sem
  assinatura: na primeira abertura, botão direito → Abrir (ou
  `xattr -dr com.apple.quarantine /Applications/nahshot.app`).
- Linux: adiado (ver "Linux, adiado" no fim).

## Decisões por plataforma

### Captura

| | Windows | macOS |
|---|---|---|
| Overlay | próprio (winit + softbuffer) | `screencapture -i` do sistema |
| Anotações | sim | não |
| Print Screen | hook `WH_KEYBOARD_LL` | hotkey global com o código PrintScreen (F13) |
| Atalho alternativo | `global-hotkey` | `global-hotkey` (Carbon, thread principal) |
| Aviso "print salvo" | toast nativo | notificação do sistema |
| Mostrar na pasta | Explorer `/select` | `open -R` |

**Por que o macOS não tem o overlay.** O winit só roda na thread principal no macOS,
e essa thread é do Tauri. Em vez de reescrever o overlay em cima do tao, o macOS usa
o `screencapture -i`, que é a seleção nativa do sistema (Espaço alterna para janela,
Esc cancela). A imagem vem em resolução Retina, vai para a área de transferência e
para a galeria, como um "copiar" do overlay. O `spawn_overlay` recebe um executor da
thread principal (`app.run_on_main_thread`) porque os hotkeys Carbon precisam ser
registrados lá; quando `set_hotkeys` já é chamado na thread principal, roda direto
(esperar a si mesma travaria).

### Biblioteca

O banco compara caminhos sem diferenciar maiúsculas (pastas do Windows e do macOS
costumam ser assim). Num sistema de arquivos que diferencia (APFS sensível a
maiúsculas), renomear só a caixa é outro caminho: o sync marca a linha como sumida e
a restaura no caminho novo. Corrigido um bug que isso revelou: ao restaurar uma linha
casada pelo caminho, o caminho gravado agora é o encontrado no disco (antes ficava o
antigo, que não existe mais).

### Registro do Windows

`registry` vira no-op fora do Windows (valor ausente, escrita sem efeito, tema
claro). O ajuste do Snipping Tool não existe lá.

### Textos

"Iniciar com o Windows" e "o Print Screen fica com o Windows" viraram neutros
("Iniciar com o sistema", "fica com o sistema") nos três idiomas.

### Bundles

`tauri.macos.conf.json` (app, dmg, `icon.icns`, macOS 10.15+) é mesclado pelo Tauri
sobre o `tauri.conf.json`, que continua só com NSIS. No macOS o app roda como
acessório (só na barra de menus, sem ícone no Dock).

## Testes

- Testes que dependem do sistema ficaram condicionais: registro e hook (só Windows),
  registro real de hotkeys (ignorado fora do Windows, precisa de sessão gráfica),
  `relocate` com arquivo travado (Windows: `share_mode(0)`; Unix: pasta sem permissão
  de escrita).
- Caminhos de teste escritos no formato do Windows passaram a ser montados para o SO.
- Novos: `triggers` dos hotkeys, leitura e cancelamento do `screencapture` no macOS,
  `set_hotkeys` sem travar, registro no-op.
- Validado: Windows local (fmt, clippy e testes), clippy do macOS (aarch64) por
  cross-check, e Windows e macOS no CI.

## Linux, adiado

O build de Linux chegou a sair (deb, rpm e AppImage, overlay via X11 testado em
Xvfb), mas foi tirado deste escopo antes de fechar dois problemas vistos no teste do
app inteiro:

- O watcher da biblioteca entrava em loop de sync: o inotify reporta leituras
  (`Access`) como eventos, e o próprio sync lê a pasta.
- A janela de boas-vindas não aparecia no teste em Xvfb (aparecia no WSLg), sem causa
  confirmada.

O que ficou no código: os ramos `cfg` de Linux do overlay (X11, tela cheia sem borda
por monitor), das fontes e do "mostrar na pasta" (D-Bus `FileManager1`). Compilam,
mas não são distribuídos nem rodam no CI. Para retomar: dependências de build
(WebKitGTK 4.1, AppIndicator, libxcb/xrandr, libxkbcommon-x11, PipeWire, D-Bus),
`tauri.linux.conf.json` com deb/rpm/appimage e as libs X11 que o winit abre em tempo
de execução, a entrada `linux-x86_64` no `latest.json`, e os dois problemas acima.
