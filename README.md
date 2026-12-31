<div align="center">

<img src="packaging/icons/recortei.svg" alt="" width="96" height="96">

# Recortei

**Aperte uma tecla, recorte ou grave a tela, anote e compartilhe.**<br>
Captura de área com anotações, inspirada no ShareX: leve, nativa e open source.

[![CI](https://github.com/FabioHAraujo/Recortei/actions/workflows/ci.yml/badge.svg)](https://github.com/FabioHAraujo/Recortei/actions/workflows/ci.yml)
[![Última versão](https://img.shields.io/github/v/release/FabioHAraujo/Recortei?label=vers%C3%A3o&color=d92d2a)](https://github.com/FabioHAraujo/Recortei/releases/latest)
[![Licença: GPL-3.0](https://img.shields.io/badge/licen%C3%A7a-GPL--3.0-blue)](LICENSE)
[![Plataformas](https://img.shields.io/badge/plataformas-Windows%20%7C%20Linux-555)](#download)

[**Download**](#download) · [Uso](#uso) · [Atalhos](#atalhos) · [Configuração](#configuração) · [Compilar](#compilar-a-partir-do-código)

<img src="assets/readme/recortei-hero.png" alt="Ilustração do Recortei: uma área da tela selecionada, com seta, retângulo, marca-texto, área pixelizada e marcadores numerados, e a barra de ferramentas logo abaixo" width="720">

<img src="assets/readme/gravacao.gif" alt="Animação: uma área com um gráfico é selecionada, o botão GIF é clicado, a moldura vermelha e a barrinha com o tempo aparecem, e a gravação é parada" width="720">

</div>

## Por que o Recortei

- **Aponte e clique.** Antes de arrastar, o Recortei já destaca o que está sob o mouse (janela, painel, campo, botão, imagem); um clique recorta aquilo e a roda do mouse alterna entre o elemento e o que o contém.
- **Uma tecla e pronto.** **PrintScreen** abre a captura de qualquer lugar, no Windows e no Linux. Prefere outra? Troque em **Configurações**, no ícone da bandeja.
- **Nove ferramentas de anotação**: caneta, linha, seta, retângulo, elipse, texto, marca-texto, pixelizar e numeração, cada uma com a sua tecla.
- **Copia e salva de uma vez.** Enter coloca a imagem na área de transferência e grava um PNG em `Imagens/Recortei`.
- **Grava em vídeo ou GIF.** Selecione a área e aperte Ctrl+R (vídeo) ou Ctrl+G (GIF); o arquivo já sai copiado, pronto para colar na conversa.
- **Link em um atalho.** Ctrl+U envia o recorte para o [vkdl.link](https://vkdl.link) e já copia o link. Se preferir, ligue o **envio automático** e todo recorte vira link.
- **Galeria** nas Configurações: clique copia o link, o botão do meio envia e o botão direito exclui do vkdl.link, do disco ou dos dois.
- **Vários monitores**, com uma janela de seleção por tela e suporte a telas HiDPI.
- **Leve de verdade.** Um executável só, com menos de 10 MB, sem runtime para instalar e sem conta para criar.
- **Funciona offline.** Nada sai do seu computador a não ser que você peça o envio.
- **Lembra das suas escolhas**: ferramenta, cor e espessura ficam salvas para a próxima captura.

## Download

Baixe a versão mais recente para o seu sistema. Todos os arquivos estão na [página da última release](https://github.com/FabioHAraujo/Recortei/releases/latest), junto com o `SHA256SUMS` para conferir a integridade.

> Não há versão para macOS: o projeto foca em Windows e Linux.

| Sistema | Arquivo | O que é |
|---|---|---|
| **Windows 10/11** (x86_64) | [`Recortei-Setup-x86_64.exe`](https://github.com/FabioHAraujo/Recortei/releases/latest/download/Recortei-Setup-x86_64.exe) | Instalador (recomendado) |
| | [`recortei-windows-x86_64.zip`](https://github.com/FabioHAraujo/Recortei/releases/latest/download/recortei-windows-x86_64.zip) | Versão portátil, sem instalar |
| **Debian, Ubuntu, Mint…** | [`recortei-linux-amd64.deb`](https://github.com/FabioHAraujo/Recortei/releases/latest/download/recortei-linux-amd64.deb) | Pacote `.deb` |
| **Fedora, openSUSE…** | [`recortei-linux-x86_64.rpm`](https://github.com/FabioHAraujo/Recortei/releases/latest/download/recortei-linux-x86_64.rpm) | Pacote `.rpm` |
| **Arch, Manjaro, EndeavourOS…** | [`recortei-0.3.0-1-x86_64.pkg.tar.zst`](https://github.com/FabioHAraujo/Recortei/releases/download/v0.3.0/recortei-0.3.0-1-x86_64.pkg.tar.zst) | Pacote do `pacman` |
| **Outras distros** (x86_64) | [`recortei-linux-x86_64.tar.gz`](https://github.com/FabioHAraujo/Recortei/releases/latest/download/recortei-linux-x86_64.tar.gz) | Binário + `install.sh` para o seu usuário |

Para conferir um arquivo baixado no Linux, com ele e o `SHA256SUMS` na mesma pasta:

```bash
sha256sum -c SHA256SUMS --ignore-missing
```

No Windows: `Get-FileHash .\Recortei-Setup-x86_64.exe` e compare com a linha correspondente do `SHA256SUMS`.

## Instalação

### Windows

1. Rode o `Recortei-Setup-x86_64.exe`. Ele instala só para o seu usuário, sem pedir administrador, em `%LOCALAPPDATA%\Programs\Recortei`.
2. O instalador cria o atalho no Menu Iniciar, deixa marcada a opção de **iniciar com o Windows** e abre o Recortei ao terminar.
3. Aperte **PrintScreen** para capturar. Para trocar a tecla, abra **Configurações…** no ícone da bandeja.

> [!IMPORTANT]
> **Windows 11 e a Ferramenta de Captura.** Por padrão, o Windows 11 usa a tecla Print Screen para abrir a própria Ferramenta de Captura (opção "Usar a tecla Print Screen para abrir a captura de tela"). Quando o Windows grava essa opção como ligada e o atalho está em PrintScreen, o Recortei avisa com uma notificação ao iniciar, e a janela de **Configurações** mostra o botão **Desativar no Windows**, que desliga a opção só para o seu usuário, sem pedir administrador. Pode ser preciso sair e entrar de novo no Windows para valer. Se a tecla abrir a Ferramenta de Captura sem aviso do Recortei (o Windows nem sempre grava essa opção), desligue em **Configurações → Acessibilidade → Teclado → "Usar a tecla Print Screen para abrir a captura de tela"** do Windows ou escolha outro atalho. O Recortei nunca muda essa opção sem você clicar no botão; se preferir mantê-la, escolha outro atalho, como **Insert** ou **Ctrl+Shift+S**.

> [!NOTE]
> O instalador ainda não é assinado digitalmente, então o **SmartScreen** pode mostrar o aviso "O Windows protegeu o computador". Clique em **Mais informações → Executar assim mesmo**. Se preferir, confira o arquivo pelo `SHA256SUMS` antes.

Para desinstalar, use **Configurações → Aplicativos → Aplicativos instalados → Recortei**. Não há mais nada a desfazer no Windows. Se você clicou em **Desativar no Windows**, a tecla Print Screen continua sem abrir a Ferramenta de Captura; para religar, use **Configurações → Acessibilidade → Teclado** do Windows. Instalação silenciosa: `Recortei-Setup-x86_64.exe /VERYSILENT /SUPPRESSMSGBOXES`.

A versão portátil (`.zip`) traz o `recortei.exe` com o README e a licença: extraia em qualquer pasta e rode. Ela não cria atalhos nem inicia com o Windows.

### Linux

Os pacotes instalam o binário em `/usr/bin/recortei`, o ícone e a entrada no menu de aplicativos.

```bash
# Debian, Ubuntu e derivados
sudo apt install ./recortei-linux-amd64.deb

# Fedora, openSUSE e derivados
sudo dnf install ./recortei-linux-x86_64.rpm      # ou: sudo zypper install ./recortei-linux-x86_64.rpm

# Arch Linux e derivados
sudo pacman -U ./recortei-0.3.0-1-x86_64.pkg.tar.zst
```

Depois, abra o **Recortei** pelo menu de aplicativos. Na primeira vez, ele faz sozinho a configuração do seu usuário: inicia junto com a sessão, registra o atalho de captura (**PrintScreen**) no GNOME e dá a permissão de captura do xdg-desktop-portal. Para refazer essa configuração quando quiser:

```bash
recortei --setup
```

**Outras distros (tar.gz):** extraia e rode o instalador, que copia tudo para `~/.local/bin` e roda o `recortei --setup`, sem pedir `sudo`:

```bash
tar xzf recortei-linux-x86_64.tar.gz
cd recortei-0.3.0-linux-x86_64
./install.sh
```

**Tecla de atalho:**

- **GNOME** (Wayland ou X11): o `--setup` cria um atalho personalizado que chama `recortei --capture`, com a tecla escolhida nas Configurações do Recortei (padrão **PrintScreen**).
  - O GNOME usa a Print Screen para a própria captura de tela. Por isso o Recortei tira dos atalhos de captura do GNOME só a tecla que ele passou a usar e devolve quando você troca para uma tecla sem conflito ou roda `recortei --unsetup`.
  - Trocar a tecla nas Configurações do Recortei atualiza o atalho do GNOME na hora. Se você trocar em **Configurações → Teclado → Atalhos personalizados** do GNOME, o Recortei adota a tecla nova na próxima vez que abrir.
  - Quem já tinha o atalho do Recortei no GNOME (como o **Insert** das versões em desenvolvimento) continua com a mesma tecla.
- **KDE Plasma, Xfce, Cinnamon, Hyprland, Sway e outros**: o Recortei não consegue registrar a tecla sozinho. Crie no seu ambiente um atalho global (por exemplo, **PrintScreen**) para o comando `recortei --capture`. A janela de Configurações mostra essa instrução com a tecla escolhida.

**Ícone na bandeja:** no GNOME é preciso a extensão [AppIndicator](https://extensions.gnome.org/extension/615/appindicator-support/) (já vem ativa no Ubuntu). Sem ela, o Recortei funciona normalmente, só não aparece o ícone; as Configurações abrem com `recortei --settings`.

**Desinstalar:** o pacote não mexe na configuração do seu usuário, então rode antes o `recortei --unsetup` (sem `sudo`, num terminal da sua sessão gráfica: sem ela o GNOME não grava a mudança e o comando avisa com erro). Ele remove o início automático e o atalho do Recortei no GNOME e devolve os atalhos de captura do GNOME:

```bash
recortei --unsetup
sudo apt remove recortei      # ou: sudo dnf remove recortei / sudo zypper remove recortei / sudo pacman -R recortei
```

Na instalação pelo tar.gz, o `./install.sh --uninstall` já roda o `recortei --unsetup` e remove os arquivos. Nos dois casos, seus recortes e o `config.json` ficam.

### Atualizações

A partir da 0.1.1, o Recortei se atualiza sozinho, sem passar pelo instalador. Pouco depois de abrir e depois de hora em hora, ele consulta a última release no GitHub. Quando há versão nova, baixa em segundo plano e confere a assinatura com a chave embutida no app.

- **Windows** (instalador ou zip portátil) e **Linux pelo tar.gz** (`~/.local/bin`): o executável é trocado no lugar. A versão nova entra na próxima vez que o Recortei abrir; para usar na hora, clique em **Reiniciar para atualizar** no ícone da bandeja.
- **Linux pelo `.deb` ou `.rpm`** (instalado em `/usr/bin`): o pacote novo é baixado e conferido do mesmo jeito. Clique em **Atualizar para x.y.z** no ícone da bandeja: o sistema pede a senha de administrador (polkit), o `dpkg`/`rpm` instala o pacote — o banco de pacotes fica em dia — e o Recortei reabre já na versão nova. Cancelar o pedido de senha não muda nada; dá para tentar de novo depois.
- **Arch Linux, `/nix`, `/snap` e Flatpak**: quem atualiza é o gerenciador de pacotes; o Recortei só avisa que há versão nova.
- Para desligar, defina a variável de ambiente `RECORTEI_NO_UPDATE=1`.

## Uso

1. Aperte **PrintScreen** (ou o atalho que você escolheu) e arraste para selecionar a área. Funciona com vários monitores.
   - **Destaque automático:** passe o mouse e o que estiver embaixo fica marcado (janela, painel, campo, botão, imagem…). Um **clique sem arrastar** seleciona o destaque; a **roda do mouse** troca para o elemento maior que o contém (para cima) ou volta para o menor (para baixo). As regiões vêm das bordas da própria imagem, em qualquer sistema; no Windows, entram também as janelas e os controles informados pelo sistema.
   - **Clicar fora da área** com qualquer ferramenta de desenho troca para a ferramenta **Selecionar** e começa uma seleção nova (fora da área não dá para desenhar). Um clique simples, sem arrastar, mantém a área atual.
2. Anote com a barra de ferramentas que aparece logo abaixo da seleção.
3. **Enter**, **Ctrl+C**, **duplo clique** dentro da área ou o atalho de captura de novo: copia a imagem para a área de transferência e salva em `Imagens/Recortei`. Com o **envio automático** ligado, Enter, duplo clique, o botão ✓ e o atalho enviam para o vkdl.link (como o Ctrl+U); o **Ctrl+C** continua copiando a imagem.
4. **Botão da nuvem** (ou **Ctrl+U**): envia o recorte para o [vkdl.link](https://vkdl.link), copia o link e também salva uma cópia em `Imagens/Recortei`.

Os arquivos são salvos como `Recorte_AAAA-MM-DD_HH-MM-SS.png` na pasta de imagens do sistema (por exemplo, `~/Imagens/Recortei` no Linux e `C:\Users\<você>\Pictures\Recortei` no Windows).

### Gravar vídeo ou GIF

1. Selecione a área como num recorte e clique na câmera (**Ctrl+R**, vídeo) ou em **GIF** (**Ctrl+G**) na barra. A área precisa ter pelo menos 64×64 pixels.
2. Para parar, aperte o **atalho de captura** de novo ou use **Parar gravação** no ícone da bandeja. No Windows, uma moldura vermelha marca a área, e a barrinha ao lado mostra o tempo e tem os botões de parar e de descartar; a barrinha não aparece na gravação.
3. O arquivo vai para `Imagens/Recortei` e para a área de transferência.

- **Vídeo:** 30 quadros por segundo, sem áudio. MP4 (H.264) no Windows; no Linux, MP4 se o GStreamer tiver um codificador H.264, senão WebM.
- **GIF:** 12 quadros por segundo, até 60 segundos, reduzido para no máximo 1280 pixels no lado maior.
- As anotações são da imagem parada e não entram na gravação. A Galeria e o envio para o vkdl.link continuam só com imagens PNG.
- **Linux:** na primeira vez, o sistema pergunta qual tela compartilhar; escolha a da área selecionada. É preciso ter o GStreamer com o plugin do PipeWire (no Debian/Ubuntu: `gstreamer1.0-tools`, `gstreamer1.0-plugins-base`, `gstreamer1.0-plugins-good` e `gstreamer1.0-pipewire`; para MP4, também `gstreamer1.0-plugins-bad` e `gstreamer1.0-plugins-ugly`).
- **Windows N:** o vídeo precisa do Media Feature Pack (Recursos opcionais do Windows). O GIF funciona sem ele.

### Trocar o atalho

Abra **Configurações…** no ícone da bandeja (ou rode `recortei --settings`). A aba **Geral** mostra o atalho atual e sugestões prontas: **PrintScreen**, **Insert**, **Ctrl+Shift+S**, **Alt+PrintScreen**, **Ctrl+PrintScreen** e **Pause**. Para outra combinação, clique em **Gravar outra combinação** e aperte as teclas (Esc cancela).

- Valem Ctrl, Alt, Shift e Super com PrintScreen, Insert, Pause, ScrollLock, Home, End, PageUp, PageDown, Delete, F1 a F24, letras ou números. Letras e números precisam de Ctrl, Alt ou Super, para não atrapalhar a digitação.
- A troca vale na hora e fica salva. Embaixo, a janela diz se o atalho está ativo ou o que impede: outro programa usando a tecla (Windows), a Ferramenta de Captura na Print Screen (Windows 11) ou, fora do GNOME, o atalho que você precisa criar no seu ambiente.
- No GNOME, algumas teclas ficam com o sistema durante a gravação; as sugestões sempre funcionam.
- Pelo teclado: Tab e Shift+Tab passam pelos botões, Enter ou Espaço ativam e Esc fecha a janela.

### Ferramentas

| Tecla | Ferramenta | Para quê |
|:---:|---|---|
| <kbd>V</kbd> | Selecionar | Seleciona, ajusta e reposiciona a área (clicar fora da área com outra ferramenta já volta para ela) |
| <kbd>P</kbd> | Caneta | Desenho livre |
| <kbd>L</kbd> | Linha | Retas (Shift trava em 45°) |
| <kbd>A</kbd> | Seta | Aponta o que importa |
| <kbd>R</kbd> | Retângulo | Destaca uma região (Shift faz um quadrado) |
| <kbd>E</kbd> | Elipse | Círculos e elipses (Shift faz um círculo) |
| <kbd>T</kbd> | Texto | Enter confirma, Shift+Enter quebra a linha |
| <kbd>H</kbd> | Marca-texto | Grifa sem cobrir o conteúdo |
| <kbd>B</kbd> | Pixelizar | Esconde senhas, e-mails e dados pessoais |
| <kbd>N</kbd> | Numeração | Marcadores 1, 2, 3… para um passo a passo |

### Atalhos

| Atalho | Ação |
|---|---|
| <kbd>PrintScreen</kbd> (ou o atalho escolhido) | Abre a captura; com a captura aberta, confirma |
| <kbd>Enter</kbd> | Copia a imagem e salva em `Imagens/Recortei` (com envio automático: envia e copia o link) |
| <kbd>Ctrl</kbd>+<kbd>C</kbd> | Copia a imagem e salva, sempre |
| <kbd>Ctrl</kbd>+<kbd>U</kbd> | Envia para o vkdl.link e copia o link |
| <kbd>Ctrl</kbd>+<kbd>R</kbd> | Grava a área em vídeo (o atalho de captura para) |
| <kbd>Ctrl</kbd>+<kbd>G</kbd> | Grava a área em GIF (o atalho de captura para) |
| <kbd>1</kbd> a <kbd>7</kbd> | Troca a cor |
| Roda do mouse ou <kbd>+</kbd> / <kbd>−</kbd> | Espessura (antes de selecionar, a roda troca o destaque: maior/menor) |
| Clique sem arrastar (antes de selecionar) | Seleciona o destaque sob o mouse |
| <kbd>Shift</kbd> ao arrastar | Linhas em 45°, quadrados e círculos |
| <kbd>Ctrl</kbd>+<kbd>Z</kbd> | Desfazer |
| <kbd>Ctrl</kbd>+<kbd>Y</kbd> ou <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Z</kbd> | Refazer |
| Setas (<kbd>Shift</kbd> = 10 px) | Move a área |
| <kbd>Ctrl</kbd>+setas | Redimensiona a área |
| Botão direito | Descarta a seleção e recomeça |
| <kbd>Esc</kbd> | Cancela a captura |

### Linha de comando

```text
recortei              inicia na bandeja
recortei --capture    captura agora (inicia o app se não estiver rodando)
recortei --settings   abre as Configurações (atalho, envio automático e Galeria)
recortei --quit       encerra a instância em execução
recortei --setup      Linux: configura autostart, o atalho de captura no GNOME e permissão do portal
recortei --unsetup    Linux: tira o início automático e o atalho do GNOME e devolve os atalhos de captura do GNOME (use ao desinstalar)
recortei --version    mostra a versão
recortei --help       mostra a ajuda
```

Só existe uma instância por vez: rodar `recortei --capture` ou `recortei --settings` com o app aberto apenas faz o pedido a ele. Para depurar eventos de teclado e mouse, rode com `RECORTEI_DEBUG=1`.

## Configuração

As preferências ficam em `config.json`:

| Sistema | Pasta |
|---|---|
| Linux | `~/.config/recortei/` |
| Windows | `%APPDATA%\recortei\` |

| Chave | Padrão | Descrição |
|---|---|---|
| `tool`, `color`, `width` | (a última usada) | Ferramenta, cor e espessura, salvas automaticamente |
| `upload_url` | `https://vkdl.link` | Origem do servidor de envio; o envio vai para `<upload_url>/v1/upload` |
| `upload_api_key` | (vazia) | Chave de API opcional, enviada como `Authorization: Bearer`. Sem ela, o envio é anônimo |
| `auto_upload` | `false` | Envio automático: a ação padrão da captura (Enter, duplo clique, ✓, atalho) envia para o vkdl.link. Ligue em **Configurações → Geral → Enviar sempre para o vkdl.link** |
| `hotkey` | `PrintScreen` | Atalho de captura, como `Insert`, `Ctrl+Shift+S` ou `Alt+PrintScreen`. Troque pela janela de Configurações, que aplica na hora (no GNOME, o atalho do sistema prevalece e é adotado ao abrir) |
| `linux_setup_done` | (automático) | Linux: indica que a configuração da primeira execução já foi feita |
| `screencast_token` | (automático) | Linux: permissão do portal que repete a tela escolhida na última gravação |
| `gnome_saved_bindings` | (automático) | Linux: listas originais dos atalhos de captura do GNOME, para devolver depois |

Exemplo:

```json
{
  "upload_url": "https://vkdl.link",
  "upload_api_key": "vk_sua-chave-aqui"
}
```

## Envio para o vkdl.link

O botão da nuvem (ou **Ctrl+U**) envia o recorte para o [vkdl.link](https://vkdl.link), um host de imagens de código aberto, e copia o link para a área de transferência. Uma cópia continua salva em `Imagens/Recortei`.

- **O link é público**: qualquer pessoa com ele vê a imagem. Use a ferramenta de pixelizar antes de enviar dados sensíveis.
- **Envios anônimos não têm prazo de retenção garantido**: quando o espaço acaba, os mais antigos são removidos primeiro.
- Dá para usar um servidor próprio compatível trocando o `upload_url`.

**Envio automático:** em **Configurações → Geral**, ligue **Enviar sempre para o vkdl.link**. A partir daí, Enter, duplo clique, o botão ✓ e o atalho de captura enviam o recorte e copiam o link; o Ctrl+C continua copiando a imagem. Uma cópia local é salva do mesmo jeito.

### Galeria

A aba **Galeria** das Configurações mostra os recortes de `Imagens/Recortei` (os mais novos primeiro) e os enviados, marcados com o ícone da nuvem:

- **Clique:** copia o link, se o recorte foi enviado; se não, copia a imagem.
- **Botão do meio:** envia para o vkdl.link (se ainda não foi enviado) e copia o link.
- **Botão direito:** menu com **Excluir do vkdl.link**, **Excluir do disco** e **Excluir do vkdl.link e do disco**, além de copiar o link ou a imagem e enviar. Um recorte apagado só do disco continua na galeria como "Só no vkdl.link", para você ainda poder copiar o link ou excluí-lo do servidor.
- A roda do mouse rola a lista; as miniaturas são geradas conforme aparecem.

Cada envio acrescenta uma linha em `uploads.jsonl`, na mesma pasta do `config.json`, com `url`, `delete_url`, `delete_token`, `created_at` e `path` (a cópia local, que liga o envio à Galeria; registros de versões antigas sem `path` são ligados ao arquivo pelo horário). Excluir pela Galeria acrescenta uma linha `{"deleted_url": …}`. Para apagar um arquivo enviado sem a Galeria:

```bash
curl -X DELETE -H "X-Delete-Token: <delete_token>" <delete_url>
```

## Como funciona

O Recortei é escrito em Rust. A sobreposição de seleção (uma janela por monitor) é desenhada em software com `winit`, `softbuffer` e `tiny-skia`, então a aparência é a mesma em todos os sistemas. O texto usa a fonte DejaVu Sans embutida (licença em `assets/fonts`).

| | Windows | Linux |
|---|---|---|
| Captura | GDI (`BitBlt`), todos os monitores de uma vez | xdg-desktop-portal (Wayland e X11) |
| Gravação | GDI + Media Foundation (MP4) | portal ScreenCast + GStreamer (`gst-launch-1.0`) |
| Atalho de captura | global com `RegisterHotKey` (padrão **PrintScreen**), registrado de novo na hora quando muda | atalho do ambiente → `recortei --capture` (no GNOME, criado e atualizado pelo Recortei via `gsettings`) |
| Bandeja | `tray-icon` | StatusNotifierItem (`ksni`) |
| Notificações | notificações do Windows | D-Bus (`org.freedesktop.Notifications`) |
| Instância única | mutex + named pipe | socket Unix abstrato |

No Windows, o próprio Recortei registra o atalho escolhido e captura a tela direto pelo GDI. No Linux, o Wayland não deixa um app registrar teclas globais, então quem chama a captura é o atalho do ambiente gráfico: `recortei --capture` encontra a instância que já está rodando e pede a captura a ela. A imagem da tela vem do xdg-desktop-portal, que funciona tanto no Wayland quanto no X11.

Onde está cada parte:

| Arquivo | O que faz |
|---|---|
| `src/main.rs` | Linha de comando e instância única |
| `src/app.rs` | Janelas, eventos e fluxo de captura |
| `src/overlay.rs` | Seleção, ferramentas, barra e atalhos |
| `src/draw.rs`, `src/text.rs` | Desenho das anotações e do texto |
| `src/output.rs` | Área de transferência, PNG e notificações |
| `src/x11clip.rs` | Linux: cópia do link pelo X11/XWayland (GNOME) |
| `src/record/` | Gravação em vídeo e GIF: captura, codificação e a barrinha do Windows |
| `src/upload.rs` | Envio para o vkdl.link e exclusão |
| `src/detect.rs` | Destaque sob o mouse: bordas do screenshot e janelas do sistema |
| `src/gallery.rs` | Galeria: recortes salvos, envios registrados e miniaturas |
| `src/config.rs` | `config.json` e pasta dos recortes |
| `src/hotkey.rs` | Atalho de captura: leitura, conversões e gravação |
| `src/settings/` | Janela de Configurações (abas Geral e Galeria) |
| `src/setup.rs`, `src/gnome.rs` | `--setup` e `--unsetup`; atalho do GNOME e atalhos de captura do sistema |
| `src/platform/` | Partes específicas de cada sistema |
| `packaging/` | Ícones, instalador do Windows, pacotes Linux e PKGBUILD do Arch |

## Compilar a partir do código

Requer o [Rust](https://rustup.rs) estável. No Linux, também um compilador C para linkar (`build-essential` no Debian/Ubuntu, `base-devel` no Arch).

```bash
git clone https://github.com/FabioHAraujo/Recortei.git
cd Recortei
cargo build --release      # gera target/release/recortei (recortei.exe no Windows)
cargo test                 # testes
```

Para instalar o que você compilou no seu usuário:

```bash
./install.sh                                          # Linux
powershell -ExecutionPolicy Bypass -File install.ps1  # Windows (install.ps1 -Uninstall remove)
```

O CI compila e testa cada push no Linux e no Windows. Ao criar uma tag `v*`, o workflow de release gera todos os pacotes da tabela de [Download](#download) e publica a release com o `SHA256SUMS`.

## Contribuindo

Contribuições são muito bem-vindas, principalmente testes em ambientes Linux diferentes do GNOME (KDE Plasma, Xfce, Hyprland, Sway…) e em configurações de vários monitores.

- **Encontrou um problema?** [Abra uma issue](https://github.com/FabioHAraujo/Recortei/issues) com o sistema, a versão (`recortei --version`) e os passos para reproduzir. Para problemas de teclado ou mouse, a saída com `RECORTEI_DEBUG=1` ajuda muito.
- **Quer mandar código?** Faça um fork, crie um branch e abra um pull request. Antes, rode:

  ```bash
  cargo fmt
  cargo clippy --all-targets -- -D warnings
  cargo test
  ```

- Comentários e textos da interface são em português; nomes no código, em inglês.

## Licença

O Recortei é software livre, distribuído sob a [GNU General Public License v3.0 ou posterior](LICENSE) (GPL-3.0-or-later). Você pode usar, estudar, modificar e redistribuir; versões modificadas que forem distribuídas precisam manter a mesma licença e o código aberto.

A fonte DejaVu Sans embutida tem a sua própria licença, em [`assets/fonts/LICENSE-DejaVu.txt`](assets/fonts/LICENSE-DejaVu.txt).
