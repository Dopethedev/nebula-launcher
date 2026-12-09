package dev.nebula.companion;

import dev.nebula.companion.NebulaOverlayBridge.OverlayChatLine;
import dev.nebula.companion.NebulaOverlayBridge.OverlayFriend;
import dev.nebula.companion.NebulaOverlayBridge.OverlayInvite;
import dev.nebula.companion.NebulaOverlayBridge.OverlayState;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.client.gui.DrawContext;
import net.minecraft.client.gui.screen.Screen;
import net.minecraft.client.gui.widget.ButtonWidget;
import net.minecraft.client.gui.widget.TextFieldWidget;
import net.minecraft.text.Text;
import org.lwjgl.glfw.GLFW;

public final class NebulaSocialScreen extends Screen {
    private static final int BG_PANEL = 0xE810131C;
    private static final int BG_CARD = 0xCC171B26;
    private static final int BORDER = 0xFF2D3348;
    private static final int ACCENT = 0xFF7C3AED;
    private static final int ONLINE = 0xFF22C55E;
    private static final int IN_GAME = 0xFF38BDF8;
    private static final int MUTED = 0xFF94A3B8;

    private final Screen parent;
    private String selectedChatPeer = null;
    private TextFieldWidget chatInput;
    private String renderedSnapshot = "";
    private final List<String> invitedOptimistic = new ArrayList<>();

    public NebulaSocialScreen(Screen parent) {
        super(Text.literal("Nebula Social"));
        this.parent = parent;
    }

    @Override
    protected void init() {
        rebuildLayout();
    }

    private void rebuildLayout() {
        clearChildren();
        OverlayState state = NebulaOverlayBridge.state();

        int panelW = Math.min(540, width - 32);
        int panelH = Math.min(340, height - 32);
        int left = (width - panelW) / 2;
        int top = (height - panelH) / 2;

        // Close button top-right
        addDrawableChild(
            ButtonWidget.builder(Text.literal("Done"), btn -> close())
                .dimensions(left + panelW - 64, top + 10, 54, 20)
                .build());

        // Share Local World button if in singleplayer and not yet opened
        if (client != null && !state.hosting && NebulaOverlayBridge.canOpenLanWorld(client)) {
            addDrawableChild(
                ButtonWidget.builder(Text.literal("Share World"), btn -> {
                    if (NebulaOverlayBridge.shareLocalWorld(client)) {
                        rebuildLayout();
                    }
                })
                .dimensions(left + panelW - 156, top + 10, 86, 20)
                .build());
        }

        int listW = selectedChatPeer != null ? (panelW / 2) - 14 : panelW - 24;
        int listX = left + 12;
        int rowY = top + 64;
        int maxRows = Math.min(state.friends.size(), 6);
        for (int i = 0; i < maxRows; i++) {
            OverlayFriend friend = state.friends.get(i);
            int rowTop = rowY + i * 30;
            boolean alreadyInvited = friend.invited || invitedOptimistic.contains(friend.id);
            boolean canInvite = state.hosting && !alreadyInvited;
            String inviteLabel = alreadyInvited ? "Invited" : "Invite";
            ButtonWidget inviteBtn = ButtonWidget.builder(Text.literal(inviteLabel), btn -> {
                    if (canInvite) {
                        invitedOptimistic.add(friend.id);
                        NebulaOverlayBridge.inviteFriend(friend.id);
                        btn.active = false;
                        btn.setMessage(Text.literal("Invited"));
                    }
                })
                .dimensions(listX + listW - 102, rowTop + 2, 48, 20)
                .build();
            inviteBtn.active = canInvite;
            addDrawableChild(inviteBtn);

            String chatLabel = friend.unread > 0 ? "Chat (" + friend.unread + ")" : "Chat";
            addDrawableChild(
                ButtonWidget.builder(Text.literal(chatLabel), btn -> {
                    selectedChatPeer = friend.id;
                    NebulaOverlayBridge.markChatRead(friend.id);
                    rebuildLayout();
                })
                .dimensions(listX + listW - 50, rowTop + 2, 48, 20)
                .build());
        }

        // Chat composer when a friend is selected
        if (selectedChatPeer != null) {
            int chatX = left + (panelW / 2) + 8;
            int chatW = (panelW / 2) - 20;
            int inputY = top + panelH - 34;
            String prevText = chatInput != null ? chatInput.getText() : "";
            chatInput = new TextFieldWidget(
                textRenderer, chatX, inputY, chatW - 54, 20, Text.literal("Message friend"));
            chatInput.setMaxLength(300);
            chatInput.setText(prevText);
            addDrawableChild(chatInput);
            setInitialFocus(chatInput);

            addDrawableChild(
                ButtonWidget.builder(Text.literal("Send"), btn -> submitChat())
                    .dimensions(chatX + chatW - 48, inputY, 48, 20)
                    .build());
        } else {
            chatInput = null;
        }

        // Invites dismiss buttons at bottom left
        int inviteY = top + panelH - 26 - (Math.min(state.invites.size(), 2) * 24);
        int maxInv = selectedChatPeer == null ? Math.min(state.invites.size(), 2) : 0;
        for (int i = 0; i < maxInv; i++) {
            OverlayInvite inv = state.invites.get(i);
            int y = inviteY + i * 24;
            addDrawableChild(
                ButtonWidget.builder(Text.literal("Dismiss"), btn -> {
                    NebulaOverlayBridge.dismissInvite(inv.peer);
                    rebuildLayout();
                })
                .dimensions(left + panelW - 72, y, 60, 18)
                .build());
        }

        renderedSnapshot = snapshotKey(state);
    }

    private void submitChat() {
        if (selectedChatPeer != null && chatInput != null) {
            String text = chatInput.getText().trim();
            if (!text.isEmpty()) {
                NebulaOverlayBridge.sendChat(selectedChatPeer, text);
                chatInput.setText("");
            }
        }
    }

    private String snapshotKey(OverlayState s) {
        StringBuilder sb = new StringBuilder();
        sb.append(s.hosting).append('|').append(s.session_summary).append('|');
        for (OverlayFriend f : s.friends) {
            sb.append(f.id).append(':').append(f.status).append(':').append(f.invited)
              .append(':').append(f.unread).append(':').append(f.last_messages.size()).append(';');
        }
        for (OverlayInvite i : s.invites) {
            sb.append(i.peer).append(';');
        }
        return sb.toString();
    }

    @Override
    public void tick() {
        OverlayState s = NebulaOverlayBridge.state();
        if (!snapshotKey(s).equals(renderedSnapshot)) {
            rebuildLayout();
        }
    }

    @Override
    public boolean keyPressed(int keyCode, int scanCode, int modifiers) {
        if (keyCode == GLFW.GLFW_KEY_F8 && modifiers == 0) {
            close();
            return true;
        }
        if ((keyCode == GLFW.GLFW_KEY_ENTER || keyCode == GLFW.GLFW_KEY_KP_ENTER)
                && chatInput != null && chatInput.isFocused()) {
            submitChat();
            return true;
        }
        return super.keyPressed(keyCode, scanCode, modifiers);
    }

    @Override
    public void render(DrawContext context, int mouseX, int mouseY, float delta) {
        renderBackground(context, mouseX, mouseY, delta);

        OverlayState state = NebulaOverlayBridge.state();
        int panelW = Math.min(540, width - 32);
        int panelH = Math.min(340, height - 32);
        int left = (width - panelW) / 2;
        int top = (height - panelH) / 2;

        // Outer frosted card + border + purple header accent
        context.fill(left, top, left + panelW, top + panelH, BG_PANEL);
        drawBorder(context, left, top, panelW, panelH, BORDER);
        context.fill(left, top, left + panelW, top + 2, ACCENT);

        context.drawTextWithShadow(textRenderer, "Nebula Social", left + 14, top + 12, 0xFFFFFFFF);
        String subtitle = state.session_summary.isEmpty()
            ? (state.self_name.isEmpty() ? "Ready" : "Playing as " + state.self_name)
            : state.session_summary;
        context.drawTextWithShadow(textRenderer, subtitle, left + 14, top + 26, MUTED);

        context.drawTextWithShadow(textRenderer, "Friends", left + 14, top + 48, 0xFFE2E8F0);
        int listW = selectedChatPeer != null ? (panelW / 2) - 14 : panelW - 24;
        int listX = left + 12;
        int rowY = top + 64;
        if (state.friends.isEmpty()) {
            context.drawTextWithShadow(
                textRenderer, "Add friends in Nebula Launcher.", listX, rowY + 6, MUTED);
        } else {
            int maxRows = Math.min(state.friends.size(), 6);
            for (int i = 0; i < maxRows; i++) {
                OverlayFriend friend = state.friends.get(i);
                int rowTop = rowY + i * 30;
                context.fill(listX, rowTop, listX + listW, rowTop + 24, BG_CARD);
                int dotColor = switch (friend.status) {
                    case "online" -> ONLINE;
                    case "in_game" -> IN_GAME;
                    default -> 0xFF64748B;
                };
                context.fill(listX + 6, rowTop + 9, listX + 12, rowTop + 15, dotColor);
                String name = friend.name.length() > 16
                    ? friend.name.substring(0, 15) + "..." : friend.name;
                context.drawTextWithShadow(textRenderer, name, listX + 18, rowTop + 8, 0xFFFFFFFF);
            }
        }

        if (selectedChatPeer != null) {
            int chatX = left + (panelW / 2) + 8;
            int chatW = (panelW / 2) - 20;
            int chatTop = top + 48;
            int chatBottom = top + panelH - 42;
            context.fill(chatX, chatTop, chatX + chatW, chatBottom, BG_CARD);
            drawBorder(context, chatX, chatTop, chatW, chatBottom - chatTop, BORDER);
            OverlayFriend activeFriend = state.friends.stream()
                .filter(f -> f.id.equals(selectedChatPeer))
                .findFirst()
                .orElse(null);
            String titleText = activeFriend != null ? "Chat · " + activeFriend.name : "Chat";
            context.drawTextWithShadow(textRenderer, titleText, chatX + 8, chatTop + 6, ACCENT);
            if (activeFriend != null) {
                int y = chatTop + 22;
                for (OverlayChatLine line : activeFriend.last_messages) {
                    if (y + 12 > chatBottom - 6) break;
                    String prefix = line.from_me ? "You: " : activeFriend.name + ": ";
                    String msg = prefix + line.text;
                    if (msg.length() > 34) msg = msg.substring(0, 31) + "...";
                    int color = line.from_me ? 0xFFC4B5FD : 0xFFE2E8F0;
                    context.drawTextWithShadow(textRenderer, msg, chatX + 8, y, color);
                    y += 13;
                }
            }
        } else if (!state.invites.isEmpty()) {
            int inviteY = top + panelH - 30 - (Math.min(state.invites.size(), 2) * 24);
            context.drawTextWithShadow(
                textRenderer, "Live Invites (join from Nebula Launcher)", left + 14, inviteY - 14, ONLINE);
            int maxInv = Math.min(state.invites.size(), 2);
            for (int i = 0; i < maxInv; i++) {
                OverlayInvite inv = state.invites.get(i);
                int y = inviteY + i * 24;
                context.fill(left + 12, y, left + panelW - 78, y + 20, BG_CARD);
                String text = inv.from_name + " -> " + inv.world + " (" + inv.summary + ")";
                if (text.length() > 54) text = text.substring(0, 51) + "...";
                context.drawTextWithShadow(textRenderer, text, left + 18, y + 6, 0xFFFFFFFF);
            }
        }

        super.render(context, mouseX, mouseY, delta);
    }

    private static void drawBorder(DrawContext ctx, int x, int y, int w, int h, int color) {
        ctx.fill(x, y, x + w, y + 1, color);
        ctx.fill(x, y + h - 1, x + w, y + h, color);
        ctx.fill(x, y, x + 1, y + h, color);
        ctx.fill(x + w - 1, y, x + w, y + h, color);
    }

    @Override
    public void close() {
        if (client != null) {
            client.setScreen(parent);
        }
    }
}
