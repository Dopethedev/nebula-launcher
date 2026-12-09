package dev.nebula.companion.mixin;

import dev.nebula.companion.NebulaOverlayBridge;
import dev.nebula.companion.NebulaSocialScreen;
import net.minecraft.client.gui.screen.Screen;
import net.minecraft.client.gui.screen.TitleScreen;
import net.minecraft.client.gui.widget.ButtonWidget;
import net.minecraft.text.Text;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(TitleScreen.class)
abstract class TitleScreenMixin extends Screen {
    private TitleScreenMixin(Text title) {
        super(title);
    }

    @Inject(method = "initWidgetsNormal", at = @At("RETURN"))
    private void nebula$addTitleSocialButton(int y, int spacingY, CallbackInfo ci) {
        nebula$placeSocialButton();
    }

    @Inject(method = "initWidgetsDemo", at = @At("RETURN"))
    private void nebula$addDemoSocialButton(int y, int spacingY, CallbackInfo ci) {
        nebula$placeSocialButton();
    }

    @Unique
    private void nebula$placeSocialButton() {
        int count = NebulaOverlayBridge.notificationCount();
        String label = count > 0 ? "Nebula (" + count + ")" : "Nebula Social";
        addDrawableChild(
            ButtonWidget.builder(Text.literal(label), btn -> {
                if (client != null) {
                    client.setScreen(new NebulaSocialScreen(this));
                }
            })
            .dimensions(10, 10, 108, 20)
            .build());
    }
}
