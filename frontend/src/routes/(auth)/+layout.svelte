<script lang="ts">
	import ModeToggle from '$lib/components/ModeToggle.svelte';

	let { children } = $props();
</script>

<div class="absolute top-4 right-4">
	<ModeToggle />
</div>
<main class="flex min-h-screen items-center justify-center px-4">
	<div class="w-full max-w-sm">
		<h1 class="mb-6 text-center text-2xl font-semibold tracking-tight">ourtab</h1>
		{@render children()}
	</div>
</main>
