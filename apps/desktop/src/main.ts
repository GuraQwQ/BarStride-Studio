import { mount } from 'svelte';
import App from './App.svelte';
import { applyAppearance, loadPreferences } from './lib/preferences';
import './theme.css';

applyAppearance(loadPreferences());
mount(App, { target: document.getElementById('app')! });
