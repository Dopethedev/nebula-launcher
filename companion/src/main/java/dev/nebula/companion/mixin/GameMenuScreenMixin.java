package dev.nebula.companion.mixin;

import dev.nebula.companion.NebulaOverlayBridge;
import dev.nebula.companion.NebulaSocialScreen;
import net.minecraft.client.gui.screen.GameMenuScreen;
import net.minecraft.client.gui.screen.Screen;
import net.minecraft.client.gui.widget.ButtonWidget;
import net.minecraft.text.Text;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(GameMenuScreen.class)
abstract class GameMenuScreenMixin extends Screen {
    private GameMenuScreenMixin(Text title) {
        super(title);
    }

    @Inject(method = "initWidgets", at = @At("RETURN"))
    private void nebula$addSocialButton(CallbackInfo ci) {
        int count = NebulaOverlayBridge.notificationCount();
        String label = count > 0 ? "Nebula Social (" + count + ")" : "Nebula Social [F8]";
        addDrawableChild(
            ButtonWidget.builder(Text.literal(label), btn -> {
                if (client != null) {
                    client.setScreen(new NebulaSocialScreen(this));
                }
            })
            .dimensions(10, 10, 128, 20)
            .build());
    }
}
