package io.generalpawz.lafamilia.ui.home

import android.content.Context
import android.view.Choreographer
import android.view.Surface
import android.view.TextureView
import android.view.View
import com.google.android.filament.Camera
import com.google.android.filament.ColorGrading
import com.google.android.filament.Colors
import com.google.android.filament.Engine
import com.google.android.filament.EntityManager
import com.google.android.filament.Fence
import com.google.android.filament.Filament
import com.google.android.filament.IndirectLight
import com.google.android.filament.LightManager
import com.google.android.filament.SwapChain
import com.google.android.filament.ToneMapper
import com.google.android.filament.Viewport
import com.google.android.filament.android.DisplayHelper
import com.google.android.filament.android.UiHelper
import com.google.android.filament.gltfio.AssetLoader
import com.google.android.filament.gltfio.FilamentAsset
import com.google.android.filament.gltfio.Gltfio
import com.google.android.filament.gltfio.ResourceLoader
import com.google.android.filament.gltfio.UbershaderProvider
import java.nio.ByteBuffer
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.sin
import kotlin.math.tan

/**
 * The home in 3D: a [view] that shows the model the core hands over, and a
 * camera that circles it. Everything is given back when the view leaves
 * the screen.
 *
 * [background] is the colour behind the model: red, green and blue from 0 to 1.
 */
internal class HomeScene(context: Context, background: FloatArray) {
    val view = TextureView(context)

    private val choreographer = Choreographer.getInstance()
    private val engine: Engine = run {
        Filament.init()
        Gltfio.init()
        Engine.create()
    }
    private val renderer = engine.createRenderer()
    private val scene = engine.createScene()
    private val picture = engine.createView()
    private val grading = ColorGrading.Builder().toneMapper(ToneMapper.Filmic()).build(engine)
    private val camera = engine.createCamera(engine.entityManager.create())
    private val uiHelper = UiHelper(UiHelper.ContextErrorPolicy.DONT_CHECK)
    private val displayHelper = DisplayHelper(context)
    private val materials = UbershaderProvider(engine)
    private val loader = AssetLoader(engine, materials, EntityManager.get())
    private val resources = ResourceLoader(engine)
    private val sun = EntityManager.get().create()
    private var swapChain: SwapChain? = null
    private var asset: FilamentAsset? = null
    private var alive = true
    private var width = 1
    private var height = 1

    // The camera looks at [target] from [distance] away, turned by
    // [around] about the upright and lifted by [above], both in radians.
    private val target = floatArrayOf(0f, 0f, 0f)
    private var distance = 10f
    private var around = 0.6f
    private var above = 0.9f
    private var fitted = false

    private val frame = object : Choreographer.FrameCallback {
        override fun doFrame(nanos: Long) {
            if (!alive) return
            choreographer.postFrameCallback(this)
            if (!uiHelper.isReadyToRender) return
            val chain = swapChain ?: return
            look()
            if (renderer.beginFrame(chain, nanos)) {
                renderer.render(picture)
                renderer.endFrame()
            }
        }
    }

    init {
        picture.scene = scene
        picture.camera = camera
        camera.setExposure(16f, 1f / 125f, 100f)
        picture.colorGrading = grading
        renderer.clearOptions = renderer.clearOptions.apply {
            clear = true
            clearColor = doubleArrayOf(background[0].toDouble(), background[1].toDouble(), background[2].toDouble(), 1.0)
        }
        picture.ambientOcclusionOptions = picture.ambientOcclusionOptions.apply { enabled = true }
        picture.multiSampleAntiAliasingOptions = picture.multiSampleAntiAliasingOptions.apply { enabled = true }

        // Light from the sky, brighter from above than from below so that
        // floors, walls and the tops of things read apart, and a low sun
        // from the side that casts shadows into the rooms. The irradiance
        // is a polynomial in the surface's normal: sh[0] + sh[1]·y + ….
        val sky = floatArrayOf(
            1.00f, 0.98f, 0.95f,
            0.35f, 0.35f, 0.38f,
            0f, 0f, 0f,
            0f, 0f, 0f,
        )
        scene.indirectLight = IndirectLight.Builder().irradiance(2, sky).intensity(22_000f).build(engine)
        val (r, g, b) = Colors.cct(5200f, FloatArray(3))
        LightManager.Builder(LightManager.Type.DIRECTIONAL)
            .color(r, g, b)
            .intensity(60_000f)
            .direction(-0.5f, -0.8f, -0.35f)
            .castShadows(true)
            .shadowOptions(LightManager.ShadowOptions().apply { mapSize = 2048 })
            .build(engine, sun)
        scene.addEntity(sun)

        uiHelper.renderCallback = object : UiHelper.RendererCallback {
            override fun onNativeWindowChanged(surface: Surface) {
                swapChain?.let { engine.destroySwapChain(it) }
                swapChain = engine.createSwapChain(surface, uiHelper.swapChainFlags)
                displayHelper.attach(renderer, view.display)
            }

            override fun onDetachedFromSurface() {
                displayHelper.detach()
                swapChain?.let {
                    engine.destroySwapChain(it)
                    engine.flushAndWait()
                    swapChain = null
                }
            }

            override fun onResized(w: Int, h: Int) {
                width = w
                height = h
                picture.viewport = Viewport(0, 0, w, h)
                val fence = engine.createFence()
                fence.wait(Fence.Mode.FLUSH, Fence.WAIT_FOR_EVER)
                engine.destroyFence(fence)
            }
        }
        uiHelper.attachTo(view)
        view.addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
            override fun onViewAttachedToWindow(v: View) {
                if (alive) choreographer.postFrameCallback(frame)
            }

            override fun onViewDetachedFromWindow(v: View) = destroy()
        })
    }

    /** Shows a model (a binary glTF file) in place of the one before. [refit]: the camera steps back to see all of it. */
    fun show(glb: ByteArray, refit: Boolean) {
        if (!alive) return
        asset?.let {
            scene.removeEntities(it.entities)
            loader.destroyAsset(it)
        }
        asset = loader.createAsset(ByteBuffer.wrap(glb))?.also { loaded ->
            resources.loadResources(loaded)
            loaded.releaseSourceData()
            scene.addEntities(loaded.entities)
            val renderables = engine.renderableManager
            for (entity in loaded.renderableEntities) {
                val instance = renderables.getInstance(entity)
                renderables.setCastShadows(instance, true)
                renderables.setReceiveShadows(instance, true)
            }
            if (refit || !fitted) {
                val box = loaded.boundingBox
                val (centre, half) = box.center to box.halfExtent
                if (half.any { it > 0f }) {
                    target[0] = centre[0]
                    target[1] = centre[1] - half[1]
                    target[2] = centre[2]
                    distance = max(half[0], half[2]).coerceAtLeast(1.5f) * 2.9f + half[1] * 2f
                    fitted = true
                }
            }
        }
    }

    /** Turns the camera around the home and lifts or lowers it, by fractions of the picture. */
    fun turn(dx: Float, dy: Float) {
        around -= dx * 4f
        above = (above + dy * 2.5f).coerceIn(0.12f, 1.5f)
    }

    /** Comes nearer (above 1) or steps back. */
    fun zoom(factor: Float) {
        distance = (distance / factor).coerceIn(1.5f, 150f)
    }

    /** Moves what the camera looks at along the ground, by fractions of the picture. */
    fun move(dx: Float, dy: Float) {
        val reach = distance * tan(Math.toRadians(FIELD / 2)).toFloat() * 2f
        val (sin, cos) = sin(around) to cos(around)
        target[0] += (-dx * cos - dy * sin) * reach
        target[2] += (dx * sin - dy * cos) * reach
    }

    private fun look() {
        camera.setProjection(FIELD, width.toDouble() / height, 0.1, 400.0, Camera.Fov.VERTICAL)
        val flat = distance * cos(above)
        camera.lookAt(
            (target[0] + flat * sin(around)).toDouble(),
            (target[1] + distance * sin(above)).toDouble(),
            (target[2] + flat * cos(around)).toDouble(),
            target[0].toDouble(), target[1].toDouble(), target[2].toDouble(),
            0.0, 1.0, 0.0,
        )
    }

    private fun destroy() {
        if (!alive) return
        alive = false
        choreographer.removeFrameCallback(frame)
        uiHelper.detach()
        asset?.let {
            scene.removeEntities(it.entities)
            loader.destroyAsset(it)
        }
        asset = null
        loader.destroy()
        materials.destroyMaterials()
        materials.destroy()
        resources.destroy()
        scene.indirectLight?.let { engine.destroyIndirectLight(it) }
        engine.destroyEntity(sun)
        EntityManager.get().destroy(sun)
        engine.destroyRenderer(renderer)
        engine.destroyView(picture)
        engine.destroyColorGrading(grading)
        engine.destroyScene(scene)
        engine.destroyCameraComponent(camera.entity)
        EntityManager.get().destroy(camera.entity)
        engine.destroy()
    }

    private companion object {
        /** The camera's upright angle of view, in degrees. */
        const val FIELD = 40.0
    }
}
