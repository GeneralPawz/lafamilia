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
import com.google.android.filament.View as FilamentView
import com.google.android.filament.Viewport
import com.google.android.filament.android.DisplayHelper
import com.google.android.filament.android.UiHelper
import com.google.android.filament.gltfio.AssetLoader
import com.google.android.filament.gltfio.FilamentAsset
import com.google.android.filament.gltfio.Gltfio
import com.google.android.filament.gltfio.ResourceLoader
import com.google.android.filament.gltfio.UbershaderProvider
import java.nio.ByteBuffer
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.sin
import kotlin.math.tan

/**
 * The home in 3D: a [view] that shows the model the core hands over, and a
 * camera that circles it. Everything is given back when the view leaves
 * the screen.
 * What is behind the model shows through.
 */
internal class HomeScene(private val context: Context) {
    val view = TextureView(context).apply { isOpaque = false }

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

    // Pictures still to be drawn. Nothing moves by itself in here, so the view
    // rests until something changes, and costs nothing while it does.
    private var due = 0
    private var drawn = 0
    private var waiting = false

    /** Whether the app is in front. In the background nothing is drawn, whatever changes. */
    var awake = true
        set(value) {
            field = value
            if (value) draw()
        }

    private val frame = object : Choreographer.FrameCallback {
        override fun doFrame(nanos: Long) {
            waiting = false
            if (!alive || !awake || !uiHelper.isReadyToRender) return
            val chain = swapChain ?: return
            look()
            // Filament may skip one to keep pace: then it is still due.
            if (renderer.beginFrame(chain, nanos)) {
                renderer.render(picture)
                renderer.endFrame()
                due--
                // The driver builds on a thread of its own, a little behind.
                if (++drawn == PROVEN) view.postDelayed({ Trouble.over(context) }, 2_000)
            }
            if (due > 0) next()
        }
    }

    private fun next() {
        if (waiting || !alive) return
        waiting = true
        choreographer.postFrameCallback(frame)
    }

    /** Something has changed: a few pictures, since the surface keeps more than one. */
    private fun draw() {
        due = 3
        next()
    }

    init {
        picture.scene = scene
        picture.camera = camera
        camera.setExposure(16f, 1f / 125f, 100f)
        picture.colorGrading = grading
        // The page itself is the background, in exactly its own colour.
        picture.blendMode = FilamentView.BlendMode.TRANSLUCENT
        uiHelper.isOpaque = false
        renderer.clearOptions = renderer.clearOptions.apply {
            clear = true
            clearColor = doubleArrayOf(0.0, 0.0, 0.0, 0.0)
        }
        // Soft shade in the corners. At the usual quality it is grainy on plain
        // walls; the view draws only when something changes, so it may take
        // the time.
        picture.ambientOcclusionOptions = picture.ambientOcclusionOptions.apply {
            enabled = true
            radius = 0.5f
            resolution = 1f
            quality = FilamentView.QualityLevel.ULTRA
            lowPassFilter = FilamentView.QualityLevel.HIGH
            upsampling = FilamentView.QualityLevel.HIGH
        }
        picture.multiSampleAntiAliasingOptions = picture.multiSampleAntiAliasingOptions.apply { enabled = true }
        // Once is enough: Filament's own smoothing would come on top, and there
        // are drivers that cannot build it.
        picture.antiAliasing = FilamentView.AntiAliasing.NONE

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
                draw()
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
                draw()
            }
        }
        uiHelper.attachTo(view)
        view.addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
            override fun onViewAttachedToWindow(v: View) = draw()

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
                    for (axis in 0..2) target[axis] = centre[axis]
                    distance = distanceFor(half)
                    fitted = true
                }
            }
        }
        draw()
    }

    /**
     * How far back the camera has to be for a box of these half sizes
     * around its target to fit the picture, from where it looks now.
     */
    private fun distanceFor(half: FloatArray): Float {
        val up = tan(Math.toRadians(FIELD / 2)).toFloat()
        val side = up * width / height
        val (sinA, cosA) = sin(around) to cos(around)
        val (sinV, cosV) = sin(above) to cos(above)
        var needed = 1.5f
        for (corner in 0 until 8) {
            val x = if (corner and 1 == 0) -half[0] else half[0]
            val y = if (corner and 2 == 0) -half[1] else half[1]
            val z = if (corner and 4 == 0) -half[2] else half[2]
            // The corner as the camera sees it: to the right, up, and nearer.
            val right = x * cosA - z * sinA
            val level = x * sinA + z * cosA
            val nearer = level * cosV + y * sinV
            val high = y * cosV - level * sinV
            needed = max(needed, nearer + max(abs(right) / side, abs(high) / up))
        }
        return needed * 1.08f
    }

    /** Turns the camera around the home and lifts or lowers it, by fractions of the picture. */
    fun turn(dx: Float, dy: Float) {
        around -= dx * 4f
        above = (above + dy * 2.5f).coerceIn(0.12f, 1.5f)
        draw()
    }

    /** Comes nearer (above 1) or steps back. */
    fun zoom(factor: Float) {
        distance = (distance / factor).coerceIn(1.5f, 150f)
        draw()
    }

    /** Moves what the camera looks at along the ground, by fractions of the picture. */
    fun move(dx: Float, dy: Float) {
        val reach = distance * tan(Math.toRadians(FIELD / 2)).toFloat() * 2f
        val (sin, cos) = sin(around) to cos(around)
        target[0] += (-dx * cos - dy * sin) * reach
        target[2] += (dx * sin - dy * cos) * reach
        draw()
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

/** So many pictures drawn, and the driver has built all it needs. */
private const val PROVEN = 3

/**
 * Remembers that the 3D view was begun and never got to draw. A graphics
 * driver that cannot build what Filament asks for ends the whole app, and
 * nothing here can catch that: the next time the page says so instead of
 * ending the app again.
 */
internal object Trouble {
    private const val STORE = "home3d"
    private const val BEGUN = "begun"

    private fun store(context: Context) = context.getSharedPreferences(STORE, Context.MODE_PRIVATE)

    fun seen(context: Context): Boolean = store(context).getBoolean(BEGUN, false)

    /** Written at once: the app may end before anything else is. */
    @android.annotation.SuppressLint("ApplySharedPref")
    fun begin(context: Context) {
        store(context).edit().putBoolean(BEGUN, true).commit()
    }

    fun over(context: Context) = store(context).edit().remove(BEGUN).apply()
}
