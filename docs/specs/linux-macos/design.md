# Build para Linux e macOS

## Por quê

O nahshot só existia para Windows. Queremos instaladores de Linux e macOS publicados
no mesmo release, como o mash-potato já faz (matriz Windows / macOS universal /
Linux no `release.yml`), e o CI compilando e testando os três sistemas para que nada
específico de plataforma quebre sem ninguém ver.

## Objetivos

- `release.yml` em matriz: Windows (NSIS + `.exe`), macOS universal (Apple silicon e
  Intel: `.dmg` e `.app.tar.gz`), Linux x86_64 (`.AppImage`, `.deb`, `.rpm` e
  `.tar.gz` com o binário). Um job final junta tudo e publica.
- O updater cobre as três plataformas: `latest.json` com `windows-x86_64`,
  `darwin-aarch64`/`darwin-x86_64` (o mesmo `.app.tar.gz` universal) e
  `linux-x86_64` (AppImage), mais as chaves por instalador
  (`linux-x86_64-deb`/`-rpm` quando o bundler gerou a assinatura).
- `ci.yml` roda lint (fmt + clippy) e testes em Windows, Linux e macOS.
- O Windows continua exatamente como estava (overlay, hook do Print Screen, toast).

## Fora do escopo

- Assinatura/notarização da Apple (precisa de conta paga). O app do macOS sai sem
  assinatura: na primeira abertura, botão direito → Abrir (ou
  `xattr -dr com.apple.quarantine /Applications/nahshot.app`).
- Linux ARM e Wayland nativo (ver abaixo).

## Decisões por plataforma

### Captura

| | Windows | Linux | macOS |
|---|---|---|---|
| Overlay | próprio (winit + softbuffer) | o mesmo, sempre via X11 | `screencapture -i` do sistema |
| Anotações | sim | sim | não |
| Print Screen | hook `WH_KEYBOARD_LL` | hotkey global (grab X11) | hotkey global com o código PrintScreen (F13) |
| Atalho alternativo | `global-hotkey` | `global-hotkey` (X11) | `global-hotkey` (Carbon, thread principal) |
| Aviso "print salvo" | toast nativo | notificação do sistema | notificação do sistema |
| Mostrar na pasta | Explorer `/select` | D-Bus `FileManager1.ShowItems`, senão `xdg-open` na pasta | `open -R` |

**Por que o macOS não tem o overlay.** O winit só roda na thread principal no macOS,
e essa thread é do Tauri. Em vez de reescrever o overlay em cima do tao, o macOS usa
o `screencapture -i`, que é a seleção nativa do sistema (Espaço alterna para janela,
Esc cancela). A imagem vem em resolução Retina, vai para a área de transferência e
para a galeria, como um "copiar" do overlay. O `spawn_overlay` recebe um executor da
thread principal (`app.run_on_main_thread`) porque os hotkeys Carbon precisam ser
registrados lá; quando `set_hotkeys` já é chamado na thread principal, roda direto
(esperar a si mesma travaria).

**Por que X11 no Linux.** O overlay põe uma janela em cada monitor, na posição exata,
e o Wayland não deixa um cliente posicionar janelas. Os hotkeys globais do
`global-hotkey` também são só X11. Então o loop do overlay força X11 (XWayland numa
sessão Wayland). Cada janela abre em tela cheia sem borda no seu monitor, para o
gerenciador de janelas colocá-la acima de painéis e docks. Se não houver display, o
overlay não sobe: o erro vai para o log e o app continua (galeria, bandeja).
A imagem da tela em si vem do `xcap`, que numa sessão Wayland usa o portal de
screenshot do desktop (pode pedir permissão) e no X11 lê a janela raiz. Limitação
conhecida: o GNOME segura o Print Screen (registrar falha e o erro aparece nas
configurações; o atalho alternativo continua funcionando).

### Biblioteca

O banco compara caminhos sem diferenciar maiúsculas (pastas do Windows e do macOS
são assim). No Linux, renomear só a caixa é outro caminho: o sync marca a linha como
sumida e a restaura no caminho novo. Corrigido um bug que isso revelou: ao restaurar
uma linha casada pelo caminho, o caminho gravado agora é o encontrado no disco (antes
ficava o antigo, que no Linux não existe mais).

### Registro do Windows

`registry` vira no-op fora do Windows (valor ausente, escrita sem efeito, tema
claro). O ajuste do Snipping Tool não existe lá.

### Textos

"Iniciar com o Windows" e "o Print Screen fica com o Windows" viraram neutros
("Iniciar com o sistema", "fica com o sistema") nos três idiomas.

### Bundles

`tauri.linux.conf.json` (deb, rpm, appimage; o bundler já põe WebKitGTK, GTK e o
`libayatana-appindicator` do tray nas dependências) e `tauri.macos.conf.json` (app, dmg, `icon.icns`,
macOS 10.15+) são mesclados pelo Tauri sobre o `tauri.conf.json`, que continua só
com NSIS. No macOS o app roda como acessório (só na barra de menus, sem ícone no
Dock). As dependências de build do Linux ficam em `scripts/linux-deps.sh`, usado
pelo CI e para montar a máquina local.

O Linux do release compila no `ubuntu-22.04`, o runner mais antigo, para o AppImage e
o binário rodarem em toda distro com essa glibc ou mais nova.

## Testes

- Testes que dependem do sistema ficaram condicionais: registro e hook (só Windows),
  registro real de hotkeys (ignorado fora do Windows, precisa de sessão gráfica),
  `relocate` com arquivo travado (Windows: `share_mode(0)`; Unix: pasta sem permissão
  de escrita).
- Caminhos de teste escritos no formato do Windows passaram a ser montados para o SO.
- Novos: `triggers` dos hotkeys, `file_uri` do Linux, leitura e cancelamento do
  `screencapture` no macOS, `set_hotkeys` sem travar, registro no-op.
- Validado: Windows local (clippy + testes), Linux no WSL Ubuntu 24.04 (clippy,
  testes e `tauri build` gerando deb/rpm/AppImage), macOS e os três no CI.
